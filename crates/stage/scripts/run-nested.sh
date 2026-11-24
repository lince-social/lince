#!/usr/bin/env bash
# Runs a stage-proof scenario on the nested host under the Niri compositor and makes its
# windows visible for the duration.
#
# A window that the host compositor does not show receives no frame callbacks, so nothing can
# be measured on it. Niri shows a column only while it is the active column of its workspace,
# and does not necessarily focus a window that opens by itself. This script therefore asks
# Niri, through its IPC, to focus the proof's own windows once they exist: first the idle
# output's window, then the busy one, so that each is the active column of its monitor. When
# the proof exits its windows close and Niri returns to the columns that were active before.
#
# usage: run-nested.sh <path to stage-proof> <output.json> <scenario> [stage-proof options...]
set -u
bin=$1; out=$2; shift 2
export WAYLAND_DISPLAY=${WAYLAND_DISPLAY_FOR_STAGE:-wayland-1}
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR_FOR_STAGE:-/run/user/1000}
sock=$(ls "$XDG_RUNTIME_DIR"/niri."$WAYLAND_DISPLAY".*.sock 2>/dev/null | head -1)

"$bin" "$@" --host nested > "$out" 2> "$out.err" &
pid=$!

ids_of() {
  NIRI_SOCKET=$sock niri msg --json windows 2>/dev/null | python3 -c '
import json, sys
wins = [w for w in json.load(sys.stdin) if (w.get("title") or "").startswith("Lince Stage")]
wins.sort(key=lambda w: w["title"], reverse=True)   # "output 1" (idle) first, "output 0" last
print(" ".join(str(w["id"]) for w in wins))'
}

if [ -n "$sock" ]; then
  for _ in $(seq 1 100); do
    ids=$(ids_of)
    [ -n "$ids" ] && break
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.1
  done
  sleep 0.3
  for id in $(ids_of); do
    NIRI_SOCKET=$sock niri msg action focus-window --id "$id" >/dev/null 2>&1
    sleep 0.2
  done
fi
wait "$pid"
