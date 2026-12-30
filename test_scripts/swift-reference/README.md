# swift-reference — the Swift reference harness

A SwiftPM package that compiles the **original Swift sources** of untype studio (`../../../untype-studio-s/Sources`), unchanged, and exposes them through one command-line executable, `swiftref`. The Rust port's differential tests give the same input to `swiftref` and to the Rust code and compare the outputs byte for byte (text) or sample for sample (audio).

## Layout

```
Package.swift            same dependencies and pins as ../../../untype-studio-s/Package.swift
Package.resolved         copy of untype studio's (same versions of every dependency)
Sources/
  NtakkerCore      ->    ../../../../untype-studio-s/Sources/NtakkerCore       (symbolic link)
  UntypeStudioKit  ->    ../../../../untype-studio-s/Sources/UntypeStudioKit   (symbolic link)
  swiftref/
    main.swift           the table of subcommands
    Commands/            one file per subcommand
    Support/             Subcommand, the argument parser, raw audio files, block plans
    App/PlayerController.swift -> ../../../../../../untype-studio-s/Sources/untype-studio/Model/PlayerController.swift
                         (symbolic link: the app's player file, for `player-render`)
```

The two source folders are symbolic links: nothing is copied, and nothing in `untype-studio` is ever written. `swiftref` therefore always runs the Swift code as it is on disk at build time — rebuild after the Swift project changes. If untype studio's `Package.resolved` changes, copy it here again.

Swift 5 language mode and macOS 26, as in the original package.

## Building

Build products stay off the shared volume:

```sh
swift build -c release \
  --package-path "/Volumes/My Shared Files/aiwork/tools/untype-studio/test_scripts/swift-reference" \
  --scratch-path "$HOME/Library/Caches/untype-studio-2-target/swiftref-build" \
  --product swiftref
```

The executable is then

```
$HOME/Library/Caches/untype-studio-2-target/swiftref-build/release/swiftref
```

(`release` is a link SwiftPM makes to its products folder, `out/Products/Release`.) The first build fetches the dependencies (about 4 minutes on 2026-12-26) and compiles WhisperKit and FluidAudio (about 5 minutes); later builds compile only what changed.

Tests that use the harness take its path from the environment variable `SWIFTREF_BIN`:

```sh
export SWIFTREF_BIN="$HOME/Library/Caches/untype-studio-2-target/swiftref-build/release/swiftref"
CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target/aec" cargo test -p ntakker-aec
```

## Running

```
swiftref                       lists the subcommands
swiftref <subcommand> --help   prints the subcommand's arguments
swiftref <subcommand> [args]
```

Exit codes: 0 success, 64 wrong arguments, 1 failure. Results go to the files named on the command line and to standard output; swift-log lines of the Swift code (for example the canceller's initialisation line) go to standard error.

Audio files are raw: little-endian Float32, mono, no header.

### `aec` — `SoftwareAECProcessor`, sample-aligned path

```
swiftref aec --rate <hz> --config <standard|playback|fast|stable> --block <frames> \
             <mic.f32> <ref.f32> <out.f32> [--reset-at <frame>[:clear]]…
```

Runs the microphone and reference files block by block through `processAligned(mic:reference:)` and writes what it returned to `<out.f32>` (as many frames as the microphone file).

- `--config` — the configurations the studio builds:
  - `standard`: `Configuration(sampleRate: rate)`, the live defaults (μ 0.01, step cap 1e-3, leak 1e-5);
  - `playback`: `SoftwareAECProcessor.playbackConfiguration(sampleRate:)` (μ 0.3, step cap 1, leak 1e-6, 4096 taps);
  - `fast`: what `EchoProcessor.makeCanceller(adaptation: .fast)` builds — the same call as `playback`;
  - `stable`: what `EchoProcessor.makeCanceller(adaptation: .stable)` builds (μ 0.05, step cap 0.05, leak 1e-6, 4096 taps).
- `--block` — frames per call. Block `start..<end` passes `mic[start..<end]` and `reference[start..<end]`; where the reference file is shorter than the microphone file, the reference slice is shorter or empty.
- `--reset-at <frame>` calls `resetAlignedTimeline()` before the block that starts at `<frame>`; `<frame>:clear` calls `resetAlignedTimeline(clearingEchoPath: true)`. A block never spans a reset: it is cut short at the reset's frame, and the next block starts there.

Standard output, one line: `samplesProcessed=… updatesSkippedRefSilence=… updatesSkippedDoubleTalk=… divergenceResets=…` (from `snapshotStatistics()`).

### `echo-processor` — the kit's `EchoProcessor`

```
swiftref echo-processor --rate <hz> --strength <0…1> --suppression <off|low|high> \
             --adaptation <stable|fast> --block <frames> <mic.f32> <ref.f32> <out.f32> \
             [--reset-at <frame>[:clear]]… \
             [--update-at <frame>:<strength>:<suppression>:<adaptation>]… \
             [--no-output <from>:<to>]…
```

Runs the files block by block through `EchoProcessor.process(mic:reference:produceOutput:)` (NLMS canceller → `ResidualEchoSuppressor` → strength mix). Blocks are cut as for `aec`.

- `--reset-at <frame>` calls `resetTimeline()`; `<frame>:clear` calls `resetEchoPath()`.
- `--update-at` calls `update(_:)` with the given settings before the block starting at `<frame>`.
- `--no-output <from>:<to>`: blocks starting in `from..<to` are processed with `produceOutput: false` (the canceller learns, the microphone is returned unchanged).
- Several events at one frame run in this order: updates, then resets, each in command-line order.

Standard output, one line: `latency=<frames>` (the processor's latency after the last block).

### `provider-factory`, `provider-transcribe`, `http-retry`, `azure-language-hints` — the transcription providers

Used by `crates/ntakker-providers` (its `tests/differential`). None of them contacts a real provider. `Support/ProviderSupport.swift` holds what they share.

A **case** is a JSON object in one of two forms:

- `{"env": {NAME: value…}, "overrides": {NAME: value…}}` — the path `Retranscriber.makeProvider` takes: `ConfigResolver(toolName: "ntakker", shellEnv: env, userEnv: [:], localEnv: [:]).resolve(cliOverrides:)` (with `OUTPUT_PATH` added when absent; no `.env` file is read), then `TranscriptionProviderFactoryInput(options:logger:)`.
- `{"input": {field: value…}}` — the fields of `TranscriptionProviderFactoryInput` by their Swift names (`providerId` required; dates as ISO-8601 strings, `azureOpenAIEndpoint` as a URL string).

Every result is one line of JSON with sorted keys. An error the Swift code threw is a result, not a failure: `{"result":"error","errorType":…,"localizedDescription":…}`, plus `case` and `description` for a `NtakkerError` and `code` for a `URLError`.

```
swiftref provider-factory <cases.json>
```

`<cases.json>` is an array of cases, each with a `"name"`. For each, `TranscriptionProviderFactory.build(_:)` and one line: `{"name":…,"result":"ok","swiftType":…,"id":…,"displayName":…,"modes":["batch"|"streaming"…],"chunkPolicy":"drainAll"|"silenceCut:<target>:<max>"}`, or the error with `"stage":"resolve"` (thrown by `ConfigResolver`) or `"stage":"build"` (thrown by the factory). Building `whisperkit` and `parakeet` loads no model.

```
swiftref provider-transcribe --case <case.json> --samples <samples.f32> --redirect <http://127.0.0.1:port>
```

Builds the provider of one case with the real factory and calls `transcribe(samples:source:options:)` once, with source `.microphone` and the options `Retranscriber.makeProvider` builds (`providerId` the provider's id; API key, model, language hints and key expiry from the resolved settings; no custom instruction). An optional `"options": {"languageHints": […], "customSystemInstruction": "…"}` in the case replaces those two. Prints `{"result":"ok","text":…}` or the error.

`--redirect` registers a `URLProtocol` that sends every request of `URLSession.shared` — the session the factory gives the providers — to that origin instead, with method, path, query, header fields, body and timeout unchanged, and adds the header field `X-Original-URL` with the URL the Swift code asked for. The provider code is not changed in any way; the test's local server records what arrives. Retries wait in real time, as in the app.

```
swiftref http-retry --url <url> --timeout <seconds> --max-attempts <n> --statuses <a,b,…> --base-delay <seconds> \
                    --honours-retry-after <true|false> --body <text> [--cancel-after <seconds>]
```

`HTTPRetryPolicy(label: "swiftref", maxAttempts:retryableStatuses:baseDelay:honoursRetryAfter:).send(_:session:logger:sleep:)` with a POST of `--body` to `--url` on `URLSession.shared` (not redirected). The `sleep` argument records each wait instead of sleeping. Prints `{"result":"response","status":…,"body":…,"delays":[…]}`, `{"result":"nonHTTP","delays":[…]}`, or the error with `delays`. The backoff waits carry the policy's random ±20 % jitter, so they differ from run to run; waits taken from `Retry-After` are exact. `--cancel-after` cancels the task after that many seconds.

```
swiftref azure-language-hints <cases.json>
```

`<cases.json>` is an array of `{"hints": […], "instruction": string or null}`. For each, `AzureLanguageHints.resolve(hints:customInstruction:)` and one line `{"language": string or null, "prompt": string or null}`.

### `ask-provider`, `ask-config`, `ask-request`, `ask-stream` — Ask / minutes clients

Used by `crates/ntakker-asking` (its `tests/differential.rs`). They run the original `NtakkerCore/Asking` sources; none of them contacts a real provider. All are in `Commands/AskCommands.swift`. Every result is one line of JSON with sorted keys and unescaped slashes.

A **case** names its configuration in one of two forms:

- `"env": {NAME: value…}` — resolved with `AskConfigResolver.resolve(env:)`; a thrown error is the result `{"configError": …}`.
- `"config": {"provider": raw value, "model": …, "endpoint": URL string, "contextMinutes": n, "apiKey": optional, "azureAPIVersion": optional}` — an `AskConfig` built directly, for endpoints the resolver would never produce.

An error is printed as `{"type":"NtakkerError","case":…,"description":…,"exitCode":…,"localizedDescription":…}` or, for any other error, `{"type":…,"domain":…,"code":…,"localizedDescription":…}`.

```
swiftref ask-provider <values.json>
```

`<values.json>` is an array of strings. First line: `AskProvider.allCases` with `rawValue`, `id`, `displayName`, `isCloud`. Second line: `AskConfigResolver.canonicalSources`. Then one line per string: `{"value": …, "provider": …}`, the raw value of `AskProvider(envValue:)` or null.

```
swiftref ask-config <cases.json>
```

`<cases.json>` is an array of `{"name": …, "env": {…}}`. Per case the resolved `AskConfig` (provider, model, endpoint, apiKey, azureAPIVersion, contextMinutes) or the error.

```
swiftref ask-request <cases.json>
```

`<cases.json>` is an array of cases with `"name"`, `"system"`, `"user"` and optionally `"anthropicVersion"` (the process variable `ANTHROPIC_VERSION` for that case: a string sets it, absent unsets it). For each, `AskClientFactory.make(config:urlSession:)` with a session whose `URLProtocol` captures the request and answers with an empty stream; `streamChat(system:user:)` is drained. One line per case: URL, method, header fields, timeout, body length and the body parsed as JSON. Nothing leaves the process.

```
swiftref ask-stream --timeout <shared|seconds> --cancel-after <never|tokens> --cancel-settle-ms <ms> <case.json>
```

One case (as for `ask-request`), run for real against the endpoint it names — in the tests always the scripted server on 127.0.0.1 of `crates/ntakker-asking/tests/common/server.rs`. `--timeout shared` uses `URLSession.shared`; a number builds a session with that `timeoutIntervalForRequest`. Prints `{"token": …}` per token as it arrives, then `{"end":true}` or `{"error": …}`. With `--cancel-after <n>`, the consuming task is cancelled `--cancel-settle-ms` after the n-th token (the wait lets the rest of the response arrive) and `{"cancelled":true}` is printed at that point; what the stream still delivers follows.

### `kit-text`, `kit-naming`, `kit-library`, `kit-metadata`, `kit-transcript`, `kit-calendar`, `kit-search`, `kit-updater` — UntypeStudioKit, part 1

Used by `crates/untype-studio-kit` (its `src/tests/differential`). Each reads a JSON file of cases and writes one JSON file of results (pretty-printed, keys sorted), which is committed as a golden fixture in `crates/untype-studio-kit/tests/fixtures/` — the README there has the commands that produced each file. A result repeats its inputs, every `Double`, `Float` and `Date` as the hexadecimal bit pattern (a date: of `timeIntervalSinceReferenceDate`), so the Rust test reads the inputs and the expected results from the one file. An error the Swift code threw is a result (its `errorDescription` / `localizedDescription`). `Support/Kit1Support.swift` and `Support/Kit1WAV.swift` hold what they share.

The strings of a cases file are made native Swift strings before use (`Kit1.readJSON`). `JSONSerialization` hands out `NSString`s, and a `String` that wraps one is searched by `NSString` (with ICU's regular expressions, for one) where a native `String` is searched by Swift itself; the two differ (`$` before a last line break, `\d`, combining marks). Where the app does get a bridged string, the command says so and uses `Kit1.bridged` (`versions_bridged` of `kit-text`) or parses real JSON (`changes` of `kit-updater`).

```
swiftref kit-text <cases.json> <out.json>
```

String rules, no files: search folding and `contains`, string comparison and sorting, `lowercased`, path extensions and names (`pathExtension`, `deletingPathExtension`, `appendingPathComponent`), recording names and titles, `RecordingNaming.timestampTail(of:)`, timecode links (`TimecodeLinks`), `StudioVersion` (native and bridged strings) and their order, `StudioRelease.checksum`, speaker names and labels, `MinutesScope`, the ignored words of the meeting matcher, echo filter settings, and the texts of the kit's errors.

```
swiftref kit-naming <cases.json> <out.json>
```

`RecordingNaming.timestampTail(for:)` and `name(title:current:start:)` for dates × time zones, `CalendarCommand.commandLine` for dates × time zones × calendars, and what `CalendarCommand(template:)` / `configured(_:)` accept.

```
swiftref kit-library --root <empty folder> <cases.json> <out.json>
```

`<cases.json>` is an array of cases: `name`, `tree` (entries `{"path", "kind": "file"|"dir"|"link", "size", "created", "modified", "target", "relative"}`, built under `<root>/<name>`), optionally `scan_root`, `library_root`, `ordered` (whether the order of a scan is fixed), `folders` (for `recordings(inFolder:)`), `inside` (pairs for `isInside`) and `ops` (`rename`, `ensure`, `trash-refused`, each on the recording with the given `id`). Per case: the scan (order and every recording with all it says about itself and what `RecordingFileOps` says about it, paths relative to the case folder), and after each op its result, the listing of the folder and a new scan. `dir_length` is the length of the case folder's path: a link with an absolute target is that many bytes plus its target's name, so sizes hold for a path of that length. Nothing is moved to the Trash (`trash-refused` fails if the call does not refuse).

```
swiftref kit-metadata --dir <empty folder> <cases.json> <out.json>
```

`StudioMetadata.load` on each of `files` (texts) and `files_base64` (bytes): the fields read and the file `save` writes for them, or the `DecodingError` case and its text. Also a missing file, the modes of the files `save` writes (new, over a file with mode 0600, through a link), and `LinkedMeeting` from the events of `linked_from_documents`.

```
swiftref kit-transcript --dir <empty folder> <cases.json> <out.json>
```

`SegmentTiming.placement`, `TranscriptDocument.entries`, `CutPlan` (ranges, kept ranges, durations, `map`, `isRemoved` at probes), `TranscriptRetimer.retime`, `SilenceGain.gain` and `apply`, `ChannelSilence` step by step, and `TranscriptDocument` on files (`write`, `raw`, `load`, `update`, `save` steps with the folder's files after each). `JSONEncoder` writes the members of a transcript line in no fixed order: the Rust test compares the lines parsed.

```
TZ=<zone> swiftref kit-calendar --dir <empty folder> <cases.json> <out.json>
```

`CalendarDocument.events` on `documents` / `documents_base64`, `MeetingMatcher.match` on `matches` and on generated cases (`{"generated": {"seed", "count"}}`), `MeetingLookup.match` on `lookups` (recordings with WAV files and `studio.json` written to the folder; the calendar command is a shell line that notes the days it was asked for and prints the case's document), and `CalendarCommand.events` on `runs` (shell lines: exit statuses, output, error output). A bare day in a document is read in the process's time zone, so `TZ` chooses it; the result names the zone in `time_zone`.

`CalendarCommand.run` waits for its process with `waitUntilExit()` on whatever thread the async function runs on, and now and then that wait does not return although the process has ended. The command gives each such call 10 seconds, says `a process wait did not return; running the case again` on standard error and runs the case again (`Kit1.runAsyncRetrying`).

```
swiftref kit-search --dir <empty folder> <cases.json> <out.json>
```

Builds the library `recordings` describes (audio file, transcripts, `studio.json`, creation date), scans it, and runs `TranscriptSearchIndex.update` and `search` for every one of `queries` (and the first three with each of `limits`).

```
swiftref kit-updater --dir <empty folder> <cases.json> <out.json>
```

`StudioRelease.parse` on `releases` (texts of release documents), `changes` for each of `notes`, `StudioUpdatePolicy` on `policy`, `StudioUpdateInstaller.swapScript`, `sha256(of:)` and `verify(_:satisfies:)` (on apps of the system). No network.

### `kit2b-prompts`, `kit2b-notes`, `kit2b-chunking`, `kit2b-make-provider` — UntypeStudioKit, part 2b (Ask, notes, re-transcription)

Used by `crates/untype-studio-kit` (`src/tests/differential/kit2b.rs`); results are committed in `crates/untype-studio-kit/tests/fixtures/` as `kit2b-*.json`, and the README there has the commands that produced them. Same conventions as the `kit-*` commands (results repeat their inputs, numbers and dates as bit patterns, an error is a result: its Swift type, `localizedDescription`, `NSError` domain and code, and for a `NtakkerError` its case and description). `Support/Kit2bSupport.swift` holds what they share. The `UntypeStudioKit` target is compiled with `-enable-testing` so that `@testable import` reaches the kit's `internal` functions (`forEachChunk`, `cutPoint`, `minutesUserText`, `append`) in a release build.

```
TZ=<zone> swiftref kit2b-prompts --locale <identifier> <cases.json> <out.json> -AppleLocale <identifier>
```

`StudioAsk`: its constants and two system prompts; `timecode` (long and short form) for `timecodes`; `minutesInstruction` for `languages` (`null` is no language); `transcriptText` for `transcripts` (`name`, `duration`, `speaker_names`, `entries` of `start`, `end`, `text`, `source`, `speaker`); `header` for `headers` (`name`, `at` in seconds since 1970, `duration`) with `explicit_date`, the same formatter with locale and zone set by identifier; then, for each of `asks` (a transcript's name, `question`, `recording_name`, `at`, `duration`, and `histories`: how many of `history` to pass) and each of `minutes` (× `languages` × the three scopes), a real call of `StudioAsk.ask` / `.minutes` with `env` as the environment. The request is answered inside the process by a `URLProtocol` (`Kit2bCaptureProtocol`: an empty 200), and the `system` and `user` messages are read from its body. Last, `ask` with an empty environment (`missing_config`). `-AppleLocale` must come after the file names; it is Foundation's own launch argument and sets `Locale.current`, which the command checks against `--locale`. `TZ` sets the time zone.

```
swiftref kit2b-notes --dir <empty folder> <cases.json> <out.json>
```

`StudioNotes`. A case: `name`, `file` (relative to the case's folder `<dir>/<name>`), optionally `setup` (`{"text", "mode"}` a file that is there, `{"directory": true}` a folder in its place, `{"link_to", "text"}` a link, dangling without `text`), and `steps`: `{"op": "exchange", "question", "answer", "at", "provider", "model"}`, `{"op": "minutes", "markdown", "at", "provider", "model"}`, `{"op": "append", "text"}`. After each step: the error or `null`, the file's content, its mode, whether it is a link, and the folder's names.

```
TZ=<zone> swiftref kit2b-chunking --dir <empty folder> <cases.json> <out.json>
```

`Retranscriber`. Sample buffers are described: `{"frames": n, "parts": [{"from", "to", "kind": "zero"|"const"|"noise"|"tone", "amp", "seed"}]}` (applied in order; the formulas are in `Kit2bSupport.swift`), and a track is `{"file", "rate", "channels": [buffer…], "format": "int16"|"float32"}`, written as a WAV.

- `cuts` (`name`, `samples`, `target_n`, `max_n`): `cutPoint`, `quietCut` up to the buffer's end and up to `max_n`, and the `rms` of each frame from `target_n` (at most 64).
- `files` (`name`, `policy`: `"drainAll"` or `[target, max]`, and one of `track`, `fixture`: an audio file next to the cases, `missing`: a file name that does not exist, `not_audio`: text written as `broken.wav`): every chunk `forEachChunk` hands out (start, length, checksum, fraction, peak) and the error.
- `runs` (`name`, `stem`, `tracks`, optionally `texts`: other files of the recording, `provider`: `{"id", "script", "policy", "cancel_at", "fail_at", "prepare_fails"}`, `options`: `{"provider_id", "language_hints"}`, `audio_start`, `now`): `Retranscriber.run` on the scanned recording with a scripted provider that answers call `n` with `script[n % count]`, fails at call `fail_at`, or cancels the task at call `cancel_at`. The result or error, the provider's calls, the progress reports, the folder's names, every transcript parsed, and the text of `studio.json`. `TZ` sets the zone of the file names' `yyyyMMdd-HHmm`.

```
cd <empty scratch folder> && env -i PATH=/usr/bin:/bin HOME=<scratch home> CFFIXED_USER_HOME=<scratch home> swiftref kit2b-make-provider <cases.json> <out.json>
```

`Retranscriber.makeProvider(providerId:languages:)` per case (`name`, `provider_id`, `languages`, `env`, optionally `user_file` and `local_file`): the command sets the process environment to `env`, writes `user_file` to `~/.tool-agents/ntakker/.env` and `local_file` to `./.env`, and removes both afterwards. It refuses to run unless `CFFIXED_USER_HOME` names the home folder in effect, and unless the working folder has no `.env`, so the user's settings are neither read nor written. The provider (id, display name, modes, chunk policy, Swift type) and the options, or the error with the home and working folders written as `<home>` and `<cwd>`. The on-device providers are built, not loaded: no model is fetched.

### `kit2a-dsp`, `kit2a-ops` — UntypeStudioKit, part 2a (echo filter, waveform, cutting, joining)

Used by `crates/untype-studio-kit` (`src/tests/differential/kit2a_dsp.rs` and `kit2a_ops.rs`); the README of `crates/untype-studio-kit/tests/fixtures/` says how the committed results were produced. Both use only the kit's public functions. `Support/Kit2aSupport.swift` holds what they share: the signals a case describes, the summary of a block of samples (count, SHA-256 of the samples' bits, the bits of about 64 of them), the settings, roles and silences of a request.

```
swiftref kit2a-dsp [--raw <folder>] <cases.json> <out.json>
```

No file is read but the cases. Signals are described, not listed, and computed with single-precision operations in a fixed order (`Kit2a.signal`: `noise`, `zeros`, `tone`, `delayed`, `sum`, `gated`, `tanh`), so the Rust test builds the same bits. `--raw` also writes every output as raw Float32 into a folder.

- `processor`: `EchoProcessor(sampleRate:settings:)` fed `mic` and `ref` in blocks of `block` frames; `events` (`update` with settings, `reset` = `resetTimeline()`, `clear` = `resetEchoPath()`) run before the block that starts at their frame (blocks are cut short there), and blocks that start inside a `no_output` range are processed with `produceOutput: false`. Result: `latency` and the summary of everything `process` returned.
- `suppressor`: `ResidualEchoSuppressor(overSubtraction:floor:)` on `output` and `echo` in blocks, with `reset()` at the frames of `reset_at`.
- `delay`: `EchoDelayEstimator.estimate(mic:system:)` on two envelopes (bits of the lag, or null).
- `combined`: `WaveformPeaks.combined`.
- `constants`: `maxLagMs`, `referenceMargin`, `warmUpSeconds`, `frameSize`, `hop`.

```
swiftref kit2a-ops <requests.json> <out.json>
```

Runs a list of operations, in order, on files and recordings the caller has made (in a temporary folder: the operations write next to them, and some move files to the Trash), and writes one result per request: what the function returned (numbers as bit patterns, every value the progress callback was given, the paths moved to the Trash) or the error it threw (`error`: the text the app shows, `type`: the Swift type). Recordings are found with `RecordingLibraryScanner.recordings(inFolder:)` by `folder` and `stem`; their start, length, metadata and lines are what `JoinPart.load` reads. Requests (`op`):

| `op` | Swift | fields |
|---|---|---|
| `peaks` | `WaveformPeaks.load(tracks:bucketCount:duration:)` | `tracks`, `buckets`, `duration`? |
| `per-track` | `WaveformPeaks.loadPerTrack` | `folder`, `stem`, `buckets` |
| `envelope` | `EchoDelayEstimator.envelope(of:start:seconds:)` | `file`, `start`, `seconds` |
| `estimate` | `EchoDelayEstimator.estimate(micURL:systemURL:duration:)` | `mic`, `system`, `duration` |
| `cut` | `AudioCutter.cut` | `source`, `destination`, `ranges`, `silence`, `duration` |
| `concatenate` | `AudioJoiner.concatenate` | `sources` (`file`, `length`), `destination` |
| `clean` | `EchoCleaner.clean` | `mic`, `system`, `destination`, `settings`?, `delay`? |
| `export` | `RecordingCutExporter.export` | `folder`, `stem`, `ranges`, `entries` (`loaded` / `none`), `remove_echo`, `settings`?, `silence`?, `only_role`?, `is_extract`, `copy_audio_start`?, `destination`?, `duration`?, `now` |
| `extract` | `RecordingCutExporter.extract` | `folder`, `stem`, `range`?, `only_role`?, `entries`, `silence`?, `duration`?, `now` |
| `clean-copy` | `RecordingCutExporter.cleanCopy` | `folder`, `stem`, `settings`?, `now` |
| `apply-in-place` | `RecordingCutExporter.applyInPlace` | `folder`, `stem`, `ranges`, `entries`, `silence`?, `library_root`, `duration`?, `now` |
| `write-silence` | `RecordingFileOps.writeSilence` | `folder`, `stem`, `silence`, `duration`, `library_root`, `now` |
| `join` | `RecordingJoiner.plan`, and `join` when `run` | `folder`, `stems`?, `run`, `now` |

`now` and `copy_audio_start` are seconds since 1970; `silence` is `{"microphone": [[start, end]…], "system": […], "mixed": […]}`, each range added with `ChannelSilence.add`; `settings` is `{"strength", "suppression", "adaptation"}` (absent: `.standard`). The command leaves what the operations moved to the Trash there: the caller reads the `trashed` paths and removes them.

### `player-render` — the app's `BlockReader` (the player)

```
swiftref player-render --script <file> --out <file> [--dump <file>]
```

Used by `crates/untype-studio-player` (`tests/player_render.rs`). `BlockReader` is not in the kit but in the app target, in `Sources/untype-studio/Model/PlayerController.swift`. That one file compiles on its own (it imports AVFoundation, Foundation, NtakkerCore, UntypeStudioKit and Observation), so it is part of the `swiftref` target through the symbolic link `Sources/swiftref/App/PlayerController.swift`. `PlayerController` itself is compiled too but not run: its engine is private and always plays on the output device.

The command stands where the `AVAudioPlayerNode` stands. The script (one command per line; `#` starts a comment line) drives the original `BlockReader`; every block the reader hands to `onBlock` is kept as "outstanding" until the script reports it back.

| Script line | Call |
|---|---|
| `track <microphone\|system\|mixed> <path>` | a track for `open` (the path is the rest of the line) |
| `open` | `BlockReader(tracks:)` |
| `filter <on\|off>` | `setEchoFilter` |
| `settings <strength> <off\|low\|high> <stable\|fast>` | `setSettings(EchoFilterSettings(strength:suppression:adaptation:))` |
| `mute [role]…` | `setMuted` with exactly these roles |
| `silence-clear` | `ChannelSilence.clear()`, then `setSilence` |
| `silence-add <role> <start> <end> <duration>` | `ChannelSilence.add(_:to:duration:)`, then `setSilence` |
| `delay <seconds>` | `setReferenceDelay(seconds:)` |
| `start <frame>` | `start(at:)` |
| `consume <count>` | `blockConsumed(generation:)` for the oldest `<count>` outstanding blocks (they finished playing) |
| `drain` | `consume` until nothing is outstanding |
| `stale <generation>` | `blockConsumed(generation:)` with that generation and no block |
| `cancel` | `cancel()` |
| `drop` | what `node.stop()` does: every outstanding block is reported back |
| `running` | `isRunning` |

After every `blockConsumed` the reader's queue is flushed with a read of `isRunning` (a `queue.sync`), so the block produced in answer is in the output before the next script line runs; a `block` line therefore comes before the `consumed` line that caused it.

Output (`--out`), one line per event:

```
open rate=<hz> channels=<n> length=<frames> echo=<true|false>
open-error <error.localizedDescription>            (the script ends here)
block <index> gen=<generation> frames=<n> channels=<n> last=<true|false> sha256=<hex>
start <frame>
consumed block=<index> gen=<generation> -> <true|false>     (or: consumed none)
dropped block=<index> gen=<generation> -> <true|false>
stale gen=<generation> -> <true|false>
cancel
running <true|false>
```

`sha256` is over the block's samples as little-endian Float32, channel 0 first, then channel 1. `--dump` also writes those bytes, block after block, to a file. The output holds no paths, so it can be kept as a golden file.

### `app-shell` — the text the app's shell and library sidebar show

```
swiftref app-shell <cases.json> <out.json>
```

For `crates/untype-studio` (`views/markdown_text.rs`, `views/library_sidebar.rs`). The app target is not part of this package, so the functions are copied verbatim from `Views/MarkdownText.swift` (`blocks`, `inline`) and `Views/LibrarySidebar.swift` (the key of `months`, `RecordingRow`'s date, the size in `trashMessage`); `StudioAsk.timecode` is the kit's own.

- Input: `{"markdown": [text…], "dates": [seconds since the reference date…], "bytes": [n…], "timecodes": [seconds…]}`.
- Output: `locale`, `zone` (of the machine that ran it), and
  - `markdown[]`: `in`, and `blocks[]` with `kind` (`heading` with `level`, `bullet` with `indent` and `checked` (true / false / null), `rule`, `paragraph`), `text`, and `inline[]`: the runs of `AttributedString(markdown:)` as `text`, `intent` (the raw value of `InlinePresentationIntent`) and `link` (or null);
  - `dates[]`: `t`, `month` (the sidebar's section title, `Undated` for `Date.distantPast`) and `row` (the row's date, `.dateTime.day().month(.abbreviated).hour().minute()`);
  - `bytes[]`: `bytes` and `out` (`ByteCountFormatter.string(fromByteCount:countStyle: .file)`);
  - `timecodes[]`: `t` and `out` (`StudioAsk.timecode(t, longForm: t >= 3600)`).

Fixtures: `crates/untype-studio/tests/fixtures/app-shell.cases.json` and `app-shell.json`. The Rust test is `tests/swift_reference.rs`, `markdown_months_rows_sizes_and_timecodes_are_swifts`: it compares with the committed fixture (the dates and sizes only where the machine's locale and time zone match the fixture's), and runs `swiftref` itself when `SWIFTREF_BIN` is set.

### `inspector-format` — the inspector's and the join view's dates and numbers

```
swiftref inspector-format <cases.json> <out.json>
```

For `crates/untype-studio/src/views/inspector_pane.rs` and `join_view.rs`. The app target is not part of this package, so the expressions are copied verbatim from `Views/InspectorPane.swift` and `Views/JoinView.swift` (the file's header names each).

- Input: `{"dates": [seconds since the reference date…], "numbers": [x…], "exports": [{onlyRole?, isExtract?, removedSeconds?, droppedLines?, echoDelay?, silencedMicrophone?, silencedSystem?}…]}`.
- Output: `locale`, `zone` (of the machine that ran it), and
  - `dates[]`: `timeRange` (`MeetingSection.timeRange` over the date and half an hour later), `audioStarted` (the Info pane's "Audio started"), `joinStart` (`JoinView.summary`), `partStart` (`PlanTable`);
  - `numbers[]`: `seconds` (`"(%.1f s)"`), `offset` (`"%+.2f s"`), `percent` (`"\(Int((x * 100).rounded())) %"`), `progress` (`"\(Int(x * 100))%"`), `pause` (`pauseRow`'s text for a pause of `x` seconds);
  - `exports[]`: `in` and `out` (`exportSummary`).

The dates depend on the machine's locale and time zone, so the Rust test (`tests/swift_reference.rs`, `inspector_and_join_dates_numbers_and_summaries_are_swifts`) compares them with the committed fixture (`tests/fixtures/inspector-format.json`) only where both match, and always when `SWIFTREF_BIN` is set.

## Adding a subcommand

1. Create `Sources/swiftref/Commands/<Name>Command.swift`. Import the modules it needs (`NtakkerCore`, `UntypeStudioKit`) and define one value and one function:

   ```swift
   let fooSubcommand = Subcommand(
       name: "foo",
       summary: "one line for the list of subcommands",
       usage: "--bar <n> <in> <out>",
       run: runFoo
   )

   private func runFoo(_ raw: [String]) throws {
       let args = try Arguments(raw)          // --option value pairs + positional arguments
       try args.allow(["bar"])                // any other option is an error
       let bar = try args.requiredInt("bar")  // nothing has a default
       let files = try args.positionals(2, "in out")
       // … call the original Swift code, write the result …
   }
   ```

   Throw `UsageError("…")` for bad arguments; any other thrown error ends the run with exit code 1.
2. Add `fooSubcommand` to the `subcommands` table in `Sources/swiftref/main.swift`.
3. Describe it in this file (arguments, input and output formats, what exactly is called).

Rules for subcommands:

- Call the original code; do not re-implement it. Where the function to call is `internal` to its module, repeat the smallest possible piece and name the Swift file and lines it comes from (as `aec --config stable` does).
- No defaults for missing arguments: a missing argument is a usage error.
- Outputs must be deterministic (no dates, no temporary paths) so they can be compared byte for byte.
- If a subcommand needs another module of untype studio (`NtakkerSettingsUI`), add a symbolic link under `Sources/` and a target in `Package.swift`, mirroring the original `Package.swift`.

`Support/RawAudio.swift` has the raw Float32 reader and writer and `BlockPlan` (blocks cut at event frames); `Support/Subcommand.swift` has `Subcommand`, `UsageError` and `Arguments`.

### `detail-format` — the detail view's colours, widths, clock and times

```sh
swiftref detail-format <cases.json> <out.json>
```

For `crates/untype-studio` (`views/recording_detail_view.rs`, `views/transcript_pane.rs`). The cases file holds `speakerKeys` (strings), `widths` (`[proposed, available]`), `clocks` (`[currentTime, duration]`), `rates` and `times` (`[x, width, duration]`); the output holds, in the same order, `speakerColors` (the index into `SpeakerColor.palette`), `widths` (`clampedInspectorWidth`), `clocks` (the player bar's text), `rates` (the speed picker's titles) and `times` (the waveform's time under a point). The expressions are copied from `TranscriptPane.swift` and `RecordingDetailView.swift`, because the app target is not part of this package. Fixture: `crates/untype-studio/tests/fixtures/detail-format.json`; the Rust test is `tests/detail_views.rs`, `speaker_colours_widths_clock_rates_and_times_are_swifts`.
