#!/bin/zsh
# Records what merely opening each Settings pane writes into the settings
# file, with the ORIGINAL SwiftUI panes (settingsref), on a temporary home.
#
#   open-panes.sh <fixtures folder> [<seed name>]
#
# For every seed file `<fixtures>/seeds/<seed>.env` (the seed `missing` has
# no file: the folder does not exist yet) and every pane, starts
# `settingsref --pane <pane>` with CFFIXED_USER_HOME pointing at a fresh
# temporary folder holding the seed, waits, stops it and copies the
# resulting `.tool-agents/ntakker/.env` to `<fixtures>/<seed>/<pane>.env`.
# With a seed name, only that seed is run. The program gets an empty
# environment (`env -i`), so nothing of the caller's shell reaches it.
set -eu
BIN="${SETTINGSREF_BIN:-$HOME/Library/Caches/untype-studio-2-target/settings-ref-build/release/settingsref}"
OUT="$1"
SCRATCH="${SCRATCH:-/private/tmp/claude-501/s/359915584338/scratchpad/settings}"
PANES=(general recording transcription asking whisperkit parakeet gemini soniox azure azureRealtime elevenlabs studio)
for seed in missing "$OUT"/seeds/*.env; do
  name="${seed:t:r}"
  if [[ $# -ge 2 && "$name" != "$2" ]]; then continue; fi
  mkdir -p "$OUT/$name"
  for pane in $PANES; do
    home="$SCRATCH/open-home/$name-$pane"
    rm -rf "$home"; mkdir -p "$home"
    if [[ "$name" != missing ]]; then
      mkdir -p "$home/.tool-agents/ntakker"; chmod 700 "$home/.tool-agents/ntakker"
      cp "$seed" "$home/.tool-agents/ntakker/.env"; chmod 600 "$home/.tool-agents/ntakker/.env"
    fi
    env -i CFFIXED_USER_HOME="$home" "$BIN" --pane "$pane" >/dev/null 2>&1 &
    pid=$!
    sleep "${WAIT:-4}"
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    cp "$home/.tool-agents/ntakker/.env" "$OUT/$name/$pane.env"
    printf '%s/%s: mode %s\n' "$name" "$pane" "$(stat -f %Lp "$home/.tool-agents/ntakker/.env")"
  done
done
