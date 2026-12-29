# Golden files of `tests/player_render.rs`

Each `<scenario>.txt` is the output of the **Swift** `BlockReader` (`Sources/untype-studio/Model/PlayerController.swift`) for the scenario of that name in `tests/player_render.rs`: one line per block it hands to the player node, with the SHA-256 of the block's samples (little-endian Float32, channel 0 then channel 1), and one line per answer of `blockConsumed` / `isRunning`.

Produced on 2026-12-27 with `swiftref player-render` (see `test_scripts/swift-reference/README.md`) over the synthetic PCM WAV files the test writes byte by byte:

```sh
SWIFTREF_BIN="$HOME/Library/Caches/untype-studio-2-target/swiftref-build/release/swiftref" \
PLAYER_RENDER_UPDATE_GOLDENS=1 \
CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target/player" \
cargo test -p untype-studio-player --test player_render
```

Without `PLAYER_RENDER_UPDATE_GOLDENS` the files are only read: the Rust reader's output must equal them, and, when `SWIFTREF_BIN` is set, the live Swift output as well.
