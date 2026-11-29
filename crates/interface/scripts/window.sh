#!/usr/bin/env bash
# Runs `lince-interface window` inside the Niri session and keeps its window visible while it runs.
#
# A window the host compositor does not show receives no frame callbacks, so nothing can be
# measured on it. Niri shows a column only while it is the active column of its workspace, so
# once the window exists this script asks Niri, through its IPC, to focus it (the same approach as
# crates/stage/scripts/run-nested.sh). Ambient conditions are recorded before and after.
#
# The program runs in a scope of its own (P-29): its pages stay out of swap, 1 GB of its memory
# is kept from reclaim, and it outweighs builds for CPU. `$out.launch.json` records the scope's
# settings as the system applied them and the swap and major-fault counts over the run.
# LINCE_INTERFACE_SCOPE=0 launches it directly.
#
# The GPU hang watcher is always armed (07-workstreams.md, GPU safety): lince-interface runs under the
# shared tools/hang-watch.sh, which kills it at the first "GPU HANG" line of the kernel log; this
# script then exits 99 and the batch scripts stop. The launch record says it was armed.
#
# usage: window.sh <path to lince-interface> <output.json> [lince-interface options before the command...] -- [window options...]
set -u
bin=$1; out=$2; shift 2
pre=()
while [ $# -gt 0 ] && [ "$1" != "--" ]; do pre+=("$1"); shift; done
[ $# -gt 0 ] && shift
export WAYLAND_DISPLAY=${WAYLAND_DISPLAY_FOR_STAGE:-wayland-1}
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR_FOR_STAGE:-/run/user/1000}
here=$(cd "$(dirname "$0")" && pwd)
ambient=$here/../../stage/scripts/ambient.py
hang=$here/../../../.agents/reports/interface-architecture/tools/hang-watch.sh
[ -x "$hang" ] || { echo "window.sh: no GPU hang watcher at $hang: not starting" >&2; exit 2; }
sock=$(ls "$XDG_RUNTIME_DIR"/niri."$WAYLAND_DISPLAY".*.sock 2>/dev/null | head -1)

python3 "$ambient" > "$out.ambient-before.json" 2>/dev/null
scope=()
if [ "${LINCE_INTERFACE_SCOPE:-1}" != 0 ] && command -v systemd-run >/dev/null; then
  scope=(systemd-run --user --scope --quiet --collect -p MemorySwapMax=0 -p MemoryLow=1G -p CPUWeight=1000)
fi
vmstat() { awk '$1 == "pswpin" || $1 == "pswpout" || $1 == "pgmajfault" { printf "%s=%s ", $1, $2 }' /proc/vmstat; }
vm_before=$(vmstat)
"$hang" "${scope[@]}" "$bin" "${pre[@]}" window "$@" --record "$out" > "$out.stdout" 2> "$out.err" &
pid=$!
# The scope as the system applied it, read while the program runs (lince-interface itself, below the
# watcher).
sleep 0.5
lpid=$(pgrep -n -f -- "--record $out" 2>/dev/null | head -1)
lpid=${lpid:-$pid}
cg=$(cut -d: -f3 "/proc/$lpid/cgroup" 2>/dev/null)
cg_settings=""
for f in cpu.weight memory.swap.max memory.low; do
  cg_settings="$cg_settings $f=$(cat "/sys/fs/cgroup$cg/$f" 2>/dev/null)"
done
pid_nice=$(awk '{ print $19 }' "/proc/$lpid/stat" 2>/dev/null)

ids_of() {
  NIRI_SOCKET=$sock niri msg --json windows 2>/dev/null | python3 -c '
import json, sys
wins = [w for w in json.load(sys.stdin) if (w.get("title") or "").startswith("Lince Stage")]
print(" ".join(str(w["id"]) for w in wins))'
}

if [ -n "$sock" ]; then
  # Focused as soon as it exists: Niri may open a new column off screen (a narrow output), and a
  # window it does not show composes frames it never presents (the record's first_presented_ms).
  for _ in $(seq 1 1200); do
    ids=$(ids_of)
    [ -n "$ids" ] && break
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.05
  done
  for id in $ids; do
    NIRI_SOCKET=$sock niri msg action focus-window --id "$id" >/dev/null 2>&1
  done
fi
wait "$pid"
status=$?
vm_after=$(vmstat)
python3 "$ambient" > "$out.ambient-after.json" 2>/dev/null
python3 - "$out.launch.json" "${#scope[@]}" "$cg" "$cg_settings" "$pid_nice" "$vm_before" "$vm_after" "$status" <<'EOF'
import json, sys
path, scoped, cg, settings, nice, before, after, status = sys.argv[1:9]
kv = lambda s: {k: int(v) for k, v in (x.split("=", 1) for x in s.split()) if v.lstrip("-").isdigit()}
b, a = kv(before), kv(after)
json.dump({
    "scope": int(scoped) > 0,
    # The GPU hang watcher was armed (tools/hang-watch.sh); 99: it stopped the run at a GPU hang.
    "hang_watcher": "armed",
    "exit": int(status) if status.lstrip("-").isdigit() else None,
    "gpu_hang": status == "99",
    "cgroup": cg,
    "settings": dict(x.split("=", 1) for x in settings.split()),
    "nice": int(nice) if nice.lstrip("-").isdigit() else None,
    # Pages swapped in and out and major faults, machine-wide, over the run.
    "vmstat_delta": {k: a[k] - b[k] for k in a if k in b},
}, open(path, "w"))
EOF
exit $status
