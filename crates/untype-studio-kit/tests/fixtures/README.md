# Fixtures of `untype-studio-kit`

Results the Swift code produced, for the comparisons in `src/tests/differential/`. For each `<name>.cases.json` (the cases, written by hand) there is a `<name>.json`: what `swiftref kit-<name>` of `test_scripts/swift-reference` wrote for it. A result file repeats its inputs, numbers and dates as hexadecimal bit patterns, so a test reads the inputs and the expected results from the one file. The README of `test_scripts/swift-reference` describes each subcommand and the shape of its cases.

`cargo test -p untype-studio-kit` reads the committed files. With `SWIFTREF_BIN` set to the `swiftref` executable, each test runs it and compares with what it writes now (the calendar tests set `TZ` themselves):

```
SWIFTREF_BIN="$HOME/Library/Caches/untype-studio-2-target/swiftref-build/release/swiftref" \
  cargo test -p untype-studio-kit differential
```

## How the files were produced

On 2026-12-27 (macOS 27.3, the Swift sources of untype studio 0.9.2), from this folder, with `SW` the `swiftref` executable and `W` an empty scratch folder:

```
$SW kit-text text.cases.json text.json
$SW kit-naming naming.cases.json naming.json
$SW kit-metadata   --dir "$W/metadata"   metadata.cases.json   metadata.json
$SW kit-transcript --dir "$W/transcript" transcript.cases.json transcript.json
$SW kit-search     --dir "$W/search"     search.cases.json     search.json
$SW kit-updater    --dir "$W/updater"    updater.cases.json    updater.json
$SW kit-library    --root "$W/library-<140 times x>" library.cases.json library.json
TZ=Europe/Athens $SW kit-calendar --dir "$W/calendar" calendar.cases.json calendar.json
for z in UTC America/New_York America/Sao_Paulo Pacific/Apia Africa/Cairo Europe/Athens; do
  TZ=$z $SW kit-calendar --dir "$W/days-${z//\//_}" calendar-days.cases.json "calendar-days.${z//\//_}.json"
done
```

Notes:

- **Calendar.** A bare day in a calendar document (`2026-06-02`) is read in the process's time zone. `calendar.json` was produced with `TZ=Europe/Athens`, and `calendar-days.<zone>.json` once per zone; each file names its zone in `time_zone`, and the test reads the documents in that zone (`CalendarDocument::events_in`), whatever the zone of the machine it runs on. `TZ=UTC` gives the zone Foundation calls `GMT`.
- **Calendar, process waits.** While `calendar.json` was produced, `swiftref` reported `a process wait did not return; running the case again` four times: the Swift `CalendarCommand.run` sometimes does not return from `waitUntilExit()`. Those cases were run again by the tool; the results are from runs that finished.
- **Library.** The root's name is long on purpose. A link with an absolute target is as many bytes as its target's path, and those bytes count in a recording's size, so each case records the length of its folder's path (`dir_length`) and the test rebuilds the case in a temporary folder with a path of that length. Creation dates the tree does not set are the time of the run; the test compares only the ones the tree sets. The order of a scan is compared where a case says `"ordered": true`.
- **Transcript.** `JSONEncoder` writes the members of a transcript line in a different order on every run; the test compares the lines parsed.
- **Text.** `versions_bridged` holds `StudioVersion` of the same texts as `NSString`s bridged to `String` (how the bundle's version reaches it); the other results are for native Swift strings.
- **Updater.** `verify` checks `/System/Applications/Calculator.app` against requirements; the swap scripts and release documents name made-up paths and addresses.

## Part 2b: Ask prompts, notes, re-transcription (`kit2b-*`)

Compared in `src/tests/differential/kit2b.rs`. The cases:

| Cases | Results | What |
| --- | --- | --- |
| `kit2b-prompts.cases.json` | `kit2b-prompts.json` | `StudioAsk`: timecodes, minutes instructions, transcripts as prompt text, headers, and the `system` / `user` messages of 17 questions and 45 minutes requests as they were sent |
| `kit2b-headers.cases.json` | `kit2b-headers.<locale>.<zone>.json` (7) | the header's date in other locales and time zones |
| `kit2b-notes.cases.json` | `kit2b-notes.json` | `StudioNotes`: the file after each `appendExchange` / `writeMinutes` / `append` |
| `kit2b-chunking.cases.json` | `kit2b-chunking.json` | `Retranscriber`: cut points of 28 sample buffers, the chunks of 22 audio files, 17 whole runs with a scripted provider |
| `kit2b-run-zones.cases.json` | `kit2b-run-zones.<zone>.json` (5) | the `yyyyMMdd-HHmm` of a run's file names in other time zones |
| `kit2b-make-provider.cases.json` | `kit2b-make-provider.json` | `Retranscriber.makeProvider` for 35 combinations of provider id, languages and settings |

`kit2b-bursts.m4a` is the input of the chunking case `aac`: the 10 s of tone bursts the WAV cases use, as mono 16 kHz AAC.

Produced on 2026-12-27 (macOS 27.3, untype studio 0.9.2), from this folder, with `SW` the `swiftref` executable and `W` an empty scratch folder holding the empty folders `home` and `cwd`:

```
TZ=Europe/Athens $SW kit2b-prompts --locale en_US kit2b-prompts.cases.json kit2b-prompts.json -AppleLocale en_US
headers() { TZ=$2 $SW kit2b-prompts --locale $1 kit2b-headers.cases.json "kit2b-headers.$1.${2//\//_}.json" -AppleLocale $1; }
headers en_US Europe/Athens; headers el_GR Europe/Athens; headers en_GB UTC; headers de_DE America/New_York
headers ja_JP Asia/Tokyo; headers ar_SA Asia/Riyadh; headers en_US Pacific/Apia
$SW kit2b-notes --dir "$W/notes" kit2b-notes.cases.json kit2b-notes.json
TZ=Europe/Athens $SW kit2b-chunking --dir "$W/chunking" kit2b-chunking.cases.json kit2b-chunking.json
for z in UTC America/New_York Pacific/Apia Asia/Kathmandu Europe/Athens; do
  TZ=$z $SW kit2b-chunking --dir "$W/zones-${z//\//_}" kit2b-run-zones.cases.json "kit2b-run-zones.${z//\//_}.json"
done
(cd "$W/cwd" && env -i PATH=/usr/bin:/bin HOME="$W/home" CFFIXED_USER_HOME="$W/home" \
  $SW kit2b-make-provider "$OLDPWD/kit2b-make-provider.cases.json" "$OLDPWD/kit2b-make-provider.json")
```

With `SWIFTREF_BIN` set the tests run these commands themselves (each in a new temporary folder; `kit2b-make-provider` with an emptied environment and a scratch home, so the user's settings are never read).

Notes:

- **Header dates.** `StudioAsk.header` writes the date with a new `DateFormatter` (full date, short time): the user's locale, with their own date and time settings, and the current time zone. A result holds `out` (what the Swift function returned) and `explicit_date` (the same formatter with the locale and the zone set by their identifiers). The test sets the locale and the zone of the Swift run (`StudioAsk::header_in`) and compares with `explicit_date`; in the committed files the two are equal. `kit2b_prompts_sent` calls `StudioAsk::ask` / `::minutes` as the app does, catches the request on a local port, and compares the messages sent after the header, which is in the locale of the machine the test runs on.
- **Questions and minutes were sent, not built.** The Swift `user` and `system` texts were read from the body of the request `StudioAsk.ask` / `.minutes` made to `URLSession.shared`, caught inside the process (`Kit2bCaptureProtocol`); nothing left the machine. The settings are `env` of the cases (provider `ollama`, a model name, a host on a closed port).
- **Notes.** Error texts name the case's folder; the Swift side writes `<folder>` in its place and the test does the same. Each case runs in a folder named after it, because Cocoa's texts name that folder.
- **Audio.** Sample buffers are described, not listed (`{"frames", "parts": [{"from", "to", "kind", "amp", "seed"}]}`); both sides compute the same values. Every chunk carries an FNV-1a checksum of its samples' bits and every WAV written its SHA-256, so the test first shows that both sides had the same input. PCM results are compared bit for bit, sample-rate conversion included. The chunks of the AAC file are compared by start and length, their peaks within 0.01 (AAC does not decode to the same bits twice).
- **Runs.** The provider is a scripted one on both sides (`ScriptedProvider`): answers from a list, an error at a chosen call, or the cancellation of the run at a chosen call. Per run: the provider's calls (count and checksum of each chunk), every progress report, the result or the error, the folder's names, every transcript parsed, and `studio.json` byte for byte.
- **Providers.** `provider.swift_type` is the Swift class and is not compared. The on-device providers (`whisperkit`, `parakeet`) are the original Swift classes in `libUntypeOnDevice.dylib`; their four cases are compared when `UNTYPE_ONDEVICE_DYLIB` names the library, and otherwise the test only requires the "provider unavailable" error. The Rust test gives the resolver the three sources of a case directly (the two files' texts parsed by `DotEnvParser` under the paths `<home>/.tool-agents/ntakker/.env` and `<cwd>/.env`); reading them from the real home folder is `ntakker-core`'s own tested code.

## Part 2a: echo filter, waveform, cutting, joining (`kit2a-*`)

Compared by `src/tests/differential/kit2a_dsp.rs` and `kit2a_ops.rs`.

- **`kit2a-dsp.cases.json` → `kit2a-dsp.json`** — `swiftref kit2a-dsp kit2a-dsp.cases.json kit2a-dsp.json`. The cases were written by a script (not kept): 72 `EchoProcessor` runs — suppression off / low / high × adaptation stable / fast × strength 0 / 0.5 / 1, at 48 kHz and 16 kHz, in blocks of 8192 and 1777 frames, each with `resetTimeline()` at frame 9000, `resetEchoPath()` at 15000, no output from 20000 to 24000, and `update` to other settings at 28000 and 34000 — and 11 more with blocks of 1 to 4096 frames, a distorted echo, a reference shorter than the microphone or empty, and a run without any output; 10 `ResidualEchoSuppressor` runs; 16 pairs of envelopes for `EchoDelayEstimator.estimate(mic:system:)`; 5 `WaveformPeaks.combined`. Signals are described and computed alike by both sides; every output is compared by the SHA-256 of its samples' bits.
- **`kit2a-ops.json`** — what Swift returned and left for the operations of `kit2a_ops.rs` (the requests and the input files are written by the test itself, in a temporary folder): recorded by
  `SWIFTREF_BIN=<swiftref> KIT2A_UPDATE_FIXTURES=1 cargo test -p untype-studio-kit kit2a_file_operations`.
  `results` are `swiftref kit2a-ops`'s results with the temporary folder replaced by `<root>`, the time stamps of folder names (local time zone) by `<now N>`, and each path moved to the Trash by a description of the item (the test removes them from the Trash). `tree` is everything under the folder afterwards: each name; text files as text; each JSONL line as its parsed object (numbers as bits) and its length; PCM audio by SHA-256, size, length, format and creation date; `.m4a` files by length, format and their level every 2048 frames (compared within 0.02, as the peaks read from an `.m4a` are within 0.001: AAC is neither encoded nor decoded to the same bits twice).
- **`kit2a-input.m4a`** — the AAC input of those operations: a copy of `kit2b-bursts.m4a` (10 s, 16 kHz, mono).
