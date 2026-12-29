#!/bin/zsh
# Screenshots of the Settings window, pane by pane, in light and dark:
#
#   shoot.sh swift|rust <seed.env> <out folder> [pane …]
#
# swift: the ORIGINAL SwiftUI panes (settingsref, see Sources/settingsref).
# rust:  `cargo run -p ntakker-settings-ui --example settings` (built first).
# Each run gets a fresh temporary home holding a copy of <seed.env> as
# `.tool-agents/ntakker/.env`; the user's real settings are never touched.
# Both programs are started with an EMPTY environment (`env -i`): the Azure
# realtime pane shows `AZURE_OPENAI_*` values of the process environment
# when the file has none, and a real key must not end up in a screenshot.
# Files: <out>/<pane>-<light|dark>-<swift|rust>.png (window only, no shadow).
set -eu
WHICH="$1"; SEED="$2"; OUT="$3"; shift 3
SCRATCH="${SCRATCH:-/private/tmp/claude-501/s/359915584338/scratchpad/settings}"
TARGET="$HOME/Library/Caches/untype-studio-2-target"
PANES=(general recording transcription asking whisperkit parakeet gemini soniox azure azureRealtime elevenlabs studio)
if [[ $# -gt 0 ]]; then PANES=("$@"); fi
mkdir -p "$OUT"
for pane in $PANES; do
  for look in light dark; do
    home="$SCRATCH/shoot-home/$WHICH-$pane-$look"
    rm -rf "$home"; mkdir -p "$home/.tool-agents/ntakker"; chmod 700 "$home/.tool-agents/ntakker"
    cp "$SEED" "$home/.tool-agents/ntakker/.env"; chmod 600 "$home/.tool-agents/ntakker/.env"
    log="$home/out.log"
    if [[ "$WHICH" == swift ]]; then
      env -i CFFIXED_USER_HOME="$home" "$TARGET/settings-ref-build/release/settingsref" --look $look --pane "$pane" >"$log" 2>&1 &
    else
      env -i "$TARGET/settings/debug/examples/settings" --$look --pane "$pane" --home "$home" >"$log" 2>&1 &
    fi
    pid=$!
    id=""
    for i in {1..80}; do
      id="$(sed -n 's/^window=\([0-9]*\).*/\1/p' "$log" | head -1)"
      [[ -n "$id" ]] && break
      sleep 0.1
    done
    sleep "${SETTLE:-1.5}"
    if [[ -n "$id" ]]; then
      screencapture -o -x -l "$id" "$OUT/$pane-$look-$WHICH.png"
      echo "$pane $look: $(grep '^window=' "$log" | head -1)"
    else
      echo "$pane $look: no window"; cat "$log"
    fi
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
done
