# apple-av reference: the Swift side of the differential test

`av_reference.swift` performs, with the framework calls of the Swift app
(`../untype-studio-s`) and in the same way, the operations that `apple_av`
wraps, and prints one `key=value` line per result. `tests/differential.rs`
does the same through the wrappers and compares.

## What is compared

| Keys | Compared with | How |
|---|---|---|
| plain keys | `expected.txt` and a live Swift run | identical text |
| `live.…` (paths, error texts in the system's language) | a live Swift run only | identical text |
| `aac.….sha` (samples decoded from AAC) | a live Swift run only | identical, or sample by sample within a tolerance (see below) |
| `aac.….cut.sha256`, `aac.….cut.size` (a re-encoded AAC file) | — | not compared |
| `nondet.…` (bytes of an `.m4a`, which holds its creation time) | — | not compared; the test checks instead that the Swift and the Rust file differ in at most 24 bytes |

The live run happens when `swiftc` is on the path (set
`APPLE_AV_REQUIRE_SWIFT=1` to fail when it is not).

## Two things the frameworks do not reproduce bit for bit

Found while building this test (macOS 27.3.1, arm64); both hold between
two Swift programs as much as between Swift and Rust.

1. **AAC decoding.** `AVAudioFile` decodes the same AAC file to one of
   two results that differ in the last bits of most samples (largest
   difference seen: 3.3e-7). Which one depends on where the decoder's
   buffers happen to be allocated: the same Swift source gives one or the
   other depending on unrelated code around the call, on the compiler's
   optimisation level, and on `MallocNanoZone` / `MallocScribble`. PCM
   files (WAV, CAF; Int16, Float32) are read identically every time. So
   for AAC input the test compares samples within `DECODE_TOLERANCE`
   (1e-5), and for a cut of an AAC file (decoded, encoded and decoded
   again) within `REENCODE_TOLERANCE`.
2. **`vDSP_DFT_Execute`.** Its results depend, in the last bit, on how
   the buffers are placed relative to 64-byte boundaries. A Swift
   `[Float]` of 512 elements always starts 32 bytes past such a boundary
   (4000 of 4000 measured), so the Swift app always gets one kind of
   result. `apple_av::vdsp::DftSetup::execute` therefore computes in
   buffers placed like Swift arrays; the `vdsp.dft` line is identical.
   The other vDSP functions wrapped here do not depend on placement.

## Other observations recorded in the output

* `read(into:frameCount:)` can return fewer frames than asked for in the
  middle of a file (`a_f32_mono_44k.wav.read_at=19399|…` for 20000).
* Reading at or past the end throws `NSOSStatusErrorDomain` -39 and leaves
  `frameLength` 0 (`….read_eof`, `….read_past`).
* `AVAudioFile` hides AAC priming: an AAC file's `length` is the number of
  frames written.
* While writing, `length` can be up to 4095 frames behind what was handed
  to `write` (Int16 mono file, writes of 8192, 100, 5000 frames: 8192,
  8292, 12388 — the same from Swift and from Rust).
* `replaceItemAt` with nothing at the destination moves the new item
  there and succeeds; with no new item it fails with `NSCocoaErrorDomain`
  512 and leaves the original.

## Regenerating `expected.txt`

On a shared (VirtioFS) volume `swiftc` can report the source as "modified
during the build": compile a copy.

```sh
T=$(mktemp -d)
cp av_reference.swift "$T/" && swiftc -O "$T/av_reference.swift" -o "$T/av_reference"
mkdir "$T/work" && "$T/av_reference" "$T/work" | grep -v -E '^(live|nondet|aac)\.' > "$T/lines"
# keep the three comment lines at the top of expected.txt, replace the rest with "$T/lines"
```

`expected.txt` was produced on macOS 27.3.1 (26C91), arm64, Swift 6.4.2.
The lines that come from the AAC *encoder* (`….size`,
`e_aac_stereo_48k.caf.sha256`) may change with the system's encoder; a
live run is the authority then.
