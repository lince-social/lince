#!/usr/bin/env bash
# Runs `lince-next window` inside the Niri session and keeps its window visible while it runs.
#
# A window the host compositor does not show receives no frame callbacks, so nothing can be
# measured on it. Niri shows a column only while it is the active column of its workspace, so
# once the window exists this script asks Niri, through its IPC, to focus it (the same approach as
# crates/stage/scripts/run-nested.sh). Ambient conditions are recorded before and after.
#
# usage: window.sh <path to lince-next> <output.json> [lince-next options before the command...] -- [window options...]
set -u
bin=$1; out=$2; shift 2
pre=()
while [ $# -gt 0 ] && [ "$1" != "--" ]; do pre+=("$1"); shift; done
[ $# -gt 0 ] && shift
export WAYLAND_DISPLAY=${WAYLAND_DISPLAY_FOR_STAGE:-wayland-1}
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR_FOR_STAGE:-/run/user/1000}
here=$(cd "$(dirname "$0")" && pwd)
ambient=$here/../../stage/scripts/ambient.py
sock=$(ls "$XDG_RUNTIME_DIR"/niri."$WAYLAND_DISPLAY".*.sock 2>/dev/null | head -1)

python3 "$ambient" > "$out.ambient-before.json" 2>/dev/null
"$bin" "${pre[@]}" window "$@" --record "$out" > "$out.stdout" 2> "$out.err" &
pid=$!

ids_of() {
  NIRI_SOCKET=$sock niri msg --json windows 2>/dev/null | python3 -c '
import json, sys
wins = [w for w in json.load(sys.stdin) if (w.get("title") or "").startswith("Lince Stage")]
print(" ".join(str(w["id"]) for w in wins))'
}

if [ -n "$sock" ]; then
  for _ in $(seq 1 600); do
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
status=$?
python3 "$ambient" > "$out.ambient-after.json" 2>/dev/null
exit $status
