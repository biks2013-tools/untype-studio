# Fixtures: recorded results of the Swift code

Each file holds what the original Swift sources of untype studio returned for the cases of one differential test, recorded through the Swift reference harness (`test_scripts/swift-reference`, executable `swiftref`). The cases themselves are defined in the test sources (`tests/differential/*.rs`); the files here are keyed by case name.

| File | Test | `swiftref` subcommand |
|---|---|---|
| `provider_factory.json` | `factory::build_matches_swift` | `provider-factory` |
| `provider_transcribe.json` | `transcribe::transcribe_matches_swift` | `provider-transcribe` (one run per case, against the test's scripted local server) |
| `http_retry.json` | `http_retry::send_matches_swift` | `http-retry` |
| `azure_language_hints.json` | `azure_language_hints::resolve_matches_swift` | `azure-language-hints` |

Recorded on 2026-12-26 (macOS 27.3, CFNetwork 3896.300.71.1.4) with:

```sh
export SWIFTREF_BIN="$HOME/Library/Caches/untype-studio-2-target/swiftref-build/release/swiftref"
UPDATE_FIXTURES=1 CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target/providers" \
  cargo test -p ntakker-providers --test differential
```

How the tests use them:

- `SWIFTREF_BIN` unset: the Rust results are compared with these files.
- `SWIFTREF_BIN` set: the Swift side runs live, the Rust results are compared with it, and these files must equal the live Swift results (the test fails if they have drifted).
- `SWIFTREF_BIN` set and `UPDATE_FIXTURES=1`: the files are rewritten from the live Swift results.

What is recorded:

- `provider_transcribe.json`: per case, the result (`text`, or the error's case, `description` and `localizedDescription`) and every request the server received: method, request target, the header fields the Swift code sets (those the transport adds on its own — `Host`, `User-Agent`, `Accept`, `Accept-Language`, `Accept-Encoding`, `Connection` — are left out), and the body. A JSON body is stored as parsed values, with the count of `/` written as `\/`; a multipart body is stored piece by piece between the boundary strings, with the random boundary replaced by `BOUNDARY` (its shape, `NtakkerBoundary-<uppercase UUID>`, is asserted for both sides). Anything longer than 512 bytes (the audio) is stored as its length and FNV-1a 64-bit hash. `X-Original-URL` is the URL the provider asked for before the test redirect.
- `http_retry.json`: the outcome, the number of requests the server saw, and the number of waits. The waits themselves are random within ±20 %; each side is checked against the band, and waits taken from `Retry-After` against the exact value.
- No key in these files is real: the cases use placeholders such as `test-key-gemini`.

`on_device/` holds two sentences spoken by macOS's `say` (16-bit little-endian, 16 kHz mono), English and Greek. Used by `tests/cohere.rs` when `UNTYPE_COHERE_RUN=1`.
