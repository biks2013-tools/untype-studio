# ondevice-bridge — the Swift side of the on-device transcription providers

WhisperKit (argmax-oss-swift 0.18.0) and Parakeet (FluidAudio 0.8.2) exist only as Swift packages. This package builds `libUntypeOnDevice.dylib`, a dynamic library with a C ABI over the **original** Swift providers of untype studio; the Rust crate `crates/ondevice-bridge` opens it at run time with `dlopen`.

## Layout

```
Package.swift            same dependencies and pins as ../../../untype-studio/Package.swift
Package.resolved         copy of untype studio's
include/untype_ondevice.h   the C API and its JSON shapes
Sources/
  NtakkerCore  ->  ../../../../untype-studio/Sources/NtakkerCore   (symbolic link, read-only)
  UntypeOnDevice/Bridge.swift       the @_cdecl functions
  ondevice-reference/main.swift     calls the original providers directly (differential test)
```

Nothing of untype studio is copied or modified. Rebuild after the Swift project changes; copy `Package.resolved` again if untype studio's changes. Swift 5 language mode, macOS 26.

The bridge builds providers with `TranscriptionProviderFactory.build` and calls the provider's own `prepare`, `transcribe` and `openStreamingSession`. It adds JSON in and out, async → sync (a detached `Task` and a semaphore) and `Task.cancel()` for running calls. The loggers use swift-log's default handler (standard error, level info), as in the Swift app, which never bootstraps logging.

## Building

```sh
swift build -c release \
  --package-path "/Volumes/My Shared Files/aiwork/tools/untype-studio-2/bridge/ondevice-bridge" \
  --scratch-path "$HOME/Library/Caches/untype-studio-2-target/ondevice-bridge-build"
```

Products (in `$HOME/Library/Caches/untype-studio-2-target/ondevice-bridge-build/release/`, a link to `out/Products/Release`):

- `libUntypeOnDevice.dylib` (about 14 MB, arm64)
- `ondevice-reference`
- `swift-transformers_Hub.bundle`, `swift-crypto_Crypto.bundle` (SwiftPM resource bundles)

## Using it from Rust

```sh
export UNTYPE_ONDEVICE_DYLIB="$HOME/Library/Caches/untype-studio-2-target/ondevice-bridge-build/release/libUntypeOnDevice.dylib"
export UNTYPE_ONDEVICE_REFERENCE_BIN="$HOME/Library/Caches/untype-studio-2-target/ondevice-bridge-build/release/ondevice-reference"
CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target/bridge" cargo test -p ondevice-bridge
# add UNTYPE_ONDEVICE_RUN_MODELS=1 for the checks that run a model (only models already on the machine) and use the network
```

The crate looks for the dylib at `$UNTYPE_ONDEVICE_DYLIB`, then `<executable dir>/../Frameworks/libUntypeOnDevice.dylib`, then `<executable dir>/libUntypeOnDevice.dylib`.

## Packaging in the `.app`

| File | Where |
|---|---|
| `libUntypeOnDevice.dylib` | `Contents/Frameworks/` |
| `swift-transformers_Hub.bundle` | `Contents/Resources/` |
| `swift-crypto_Crypto.bundle` | `Contents/Resources/` |

- The dylib links only system libraries and frameworks (`otool -L`: `/usr/lib`, `/usr/lib/swift`, `/System/Library/Frameworks`); every Swift package is linked into it statically. No other dylib is needed.
- Its install name is `@rpath/libUntypeOnDevice.dylib` and it carries `LC_RPATH @loader_path`. The Rust binary opens it by absolute path, so the Rust binary needs **no rpath** and does not link against it.
- `swift-transformers_Hub.bundle` holds the fallback tokenizer configurations (`gpt2_tokenizer_config.json`, `t5_tokenizer_config.json`) that `Hub.swift` reads through `Bundle.module` when a model has none. SwiftPM's accessor looks in `Bundle.main.resourceURL` (`Contents/Resources` of the app), then in the resource folder of the image holding the code (the dylib's folder), then in `Bundle.main.bundleURL`; if the bundle is in none of them the process stops with `fatalError("unable to find bundle named swift-transformers_Hub")`. `swift-crypto_Crypto.bundle` holds only `PrivacyInfo.xcprivacy` and is never read by code.
- Sign the dylib with the app (`codesign` signs `Contents/Frameworks` content as nested code).
- Models are not packaged: WhisperKit downloads to `~/Documents/huggingface/models/argmaxinc/whisperkit-coreml/<model>`, Parakeet to `~/Library/Application Support/FluidAudio/Models/parakeet-tdt-0.6b-v3-coreml`.

## `ondevice-reference`

```
ondevice-reference <whisperkit|parakeet> <samples.f32> <system|microphone> [languageHint…]
```

Builds the provider through the factory with only the provider id and the language hints (the Swift defaults), calls `prepare()` and `transcribe(samples:source:options:)`, and writes the text to standard output. `<samples.f32>` is raw little-endian Float32, 16 kHz mono. Exit codes: 0, 64 (arguments), 1 (failure).
