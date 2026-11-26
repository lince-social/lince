#!/usr/bin/env bash
# A 3D workspace's first frame before and after DW-26 (a World's GPU memory made on the 3D worker),
# in one hold of the shared measuring lock taken as `world` (07-workstreams.md §4): world_gpu's
# measure_a_switch_into_a_3d_workspace (a flat workspace, then a switch into the heavy room's) and
# measure_a_heavy_room_landing (the heavy room installed at the session's start), release, one
# binary run under each variant's environment, interleaved, REPS each; the kernel-log hang watcher
# armed around every run; the ambient conditions at the start and the end. The binary comes from a
# clean snapshot (snapshot.sh), its tree copied beside the results; only after both measurements
# passed on lavapipe with validation and GPU-assisted validation.
#
#   BIN=target/next-world/bins/world-gpu-dw26 nix develop .#interface -c bash crates/world/scripts/measure-memory.sh <out dir> \
#     "before:LINCE_STAGE_WORLD_WORKER=off LINCE_STAGE_WORLD_MAPPED=off" "after:" …
# TESTS (default "switch room"), REPS (default 3); HELD=1 when the caller holds the lock already.
set -u
out=${1:?usage: measure-memory.sh <out dir> <name:environment>...}
shift
[ $# -gt 0 ] || { echo "no variants"; exit 2; }
root=$(pwd)
tools=$root/.agents/reports/interface-architecture/tools
bin=${BIN:-$root/target/next-world/bins/world-gpu-dw26}
reps=${REPS:-3}
tests=${TESTS:-switch room}
mkdir -p "$out"
[ -x "$bin" ] || { echo "no binary at $bin"; exit 2; }
[ -e "$bin.tree" ] && cp "$bin.tree" "$out/$(basename "$bin").tree"
if [ "${HELD:-0}" != 1 ]; then
  "$tools/take-lock.sh" world "a 3D workspace's first frame before and after DW-26 (switch, heavy room): $*" || { echo "no lock taken: stopping"; exit 3; }
  trap '"$tools/release-lock.sh" world' EXIT INT TERM
fi
held_at=$(date +%s)
quiet=yes
[ "${HELD:-0}" = 1 ] || bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-start.json"
export LINCE_STAGE_CACHE_DIR=${LINCE_STAGE_CACHE_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache}
hung=0
for i in $(seq 1 "$reps"); do
  for t in $tests; do
    case $t in
      switch) name=measure_a_switch_into_a_3d_workspace ;;
      room) name=measure_a_heavy_room_landing ;;
      *) echo "unknown test $t"; continue ;;
    esac
    for v in "$@"; do
      [ "$hung" = 0 ] || break 3
      if [ $(( $(date +%s) - held_at )) -ge 1080 ]; then echo "$t ${v%%:*} $i: skipped, the hold's 20 minutes are nearly up"; continue; fi
      vname=${v%%:*}; envs=${v#*:}
      : > "$out/hang.txt"
      ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin" ) & watcher=$!
      sleep 1
      # shellcheck disable=SC2086
      env $envs timeout 300 "$bin" --ignored --nocapture --test-threads 1 "$name" > "$out/$t-$vname-$i.txt" 2>&1
      echo "$t $vname $i: exit $? ($(date +%T))"
      pkill -P "$watcher" 2>/dev/null; kill "$watcher" 2>/dev/null
      if [ -s "$out/hang.txt" ]; then echo "GPU HANG during $t $vname $i: $(cat "$out/hang.txt")"; hung=1; fi
    done
  done
done
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-end.json"
for v in "$@"; do
  vname=${v%%:*}
  echo "== $vname"
  grep -h "^switch\|heavy room:\|late at\|the 3D worker" "$out"/*-"$vname"-*.txt
done
echo "done in $(( $(date +%s) - held_at )) s"
