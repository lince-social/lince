#!/usr/bin/env bash
# H2 on the Stage for the 3D workstream (07-workstreams.md §4): the 60 s fly-through paced at
# 60 Hz, then back to back, each three times, under the shared measuring lock taken as `world`
# with the shared helpers, the kernel-log hang watcher armed around every run, measured runs in a
# high-weight scope, the ambient conditions recorded at the start and the end. The binary records
# its tree beside it (crates/stage/scripts/keep-bin.sh).
#
#   crates/world/scripts/measure-h2.sh <out dir> <variants...>
#
# A variant is `<name>:<environment>`, e.g. `splats:` and `nosplats:LINCE_STAGE_SPLATS=off`;
# runs of the variants interleave. BIN=<path> is the stage-proof binary
# (default target/next-world/bins/stage-proof). Run from the repository root inside the
# development shell. SECONDS_PACED (58) and SECONDS_B2B (8) set the runs' lengths; SCENARIO (h2)
# picks the proof's scenario (`flat-splats` for the flat view's cached cloud).
set -u
out=${1:?usage: measure-h2.sh <out dir> <variant...>}; shift
[ $# -gt 0 ] || set -- "splats:"
root=$(pwd)
bin=${BIN:-$root/target/next-world/bins/stage-proof}
tools=$root/.agents/reports/interface-architecture/tools
scripts=$root/crates/stage/scripts
paced=${SECONDS_PACED:-58}
b2b=${SECONDS_B2B:-8}
scenario=${SCENARIO:-h2}
mkdir -p "$out"
[ -x "$bin" ] || { echo "no binary at $bin"; exit 2; }
[ -e "$bin.tree" ] && cp "$bin.tree" "$out/binary.tree"

"$tools/take-lock.sh" world "$scenario on the Stage: $*" || { echo "no lock taken: stopping"; exit 3; }
trap '"$tools/release-lock.sh" world' EXIT INT TERM
held_at=$(date +%s)
quiet=yes
bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
python3 "$scripts/ambient.py" > "$out/ambient-start.json"
scope=()
if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --scope --quiet --collect true 2>/dev/null; then
  scope=(systemd-run --user --scope --quiet --collect -p CPUWeight=1000 -p MemorySwapMax=0 -p MemoryLow=1G)
fi
card=$(ls -d /sys/class/drm/card[0-9] 2>/dev/null | head -1)
hung=0
run() {  # run <name> <environment> <stage-proof arguments...>
  local name=$1 envs=$2; shift 2
  [ "$hung" = 0 ] || return 0
  if [ $(( $(date +%s) - held_at )) -ge 1080 ]; then echo "$name: skipped, the hold's 20 minutes are nearly up"; return 0; fi
  : > "$out/hang.txt"
  ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin $scenario" ) & local watcher=$!
  ( while :; do echo "$(cat "$card/gt_act_freq_mhz" 2>/dev/null)"; sleep 0.25; done ) > "$out/$name.clocks" & local sampler=$!
  # shellcheck disable=SC2086
  env $envs "${scope[@]}" "$bin" "$scenario" "$@" > "$out/$name.json" 2> "$out/$name.err"
  echo "$name: exit $? ($(date +%T))"
  kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
  pkill -P "$watcher" 2>/dev/null; kill "$watcher" 2>/dev/null
  if [ -s "$out/hang.txt" ]; then echo "GPU HANG during $name: $(cat "$out/hang.txt")"; hung=1; fi
}
for rep in 1 2 3; do
  for v in "$@"; do
    name=${v%%:*}; envs=${v#*:}
    # The first run of each variant keeps every frame record (the residency's fill included) and
    # the splat log on standard error.
    rec=""; log=""; [ "$rep" = 1 ] && { rec="--records $out/$name-records.json"; log="LINCE_STAGE_SPLAT_LOG=1"; }
    # shellcheck disable=SC2086
    run "$name-paced-$rep" "$envs $log" --seconds "$paced" $rec
  done
  for v in "$@"; do
    name=${v%%:*}; envs=${v#*:}
    run "$name-b2b-$rep" "$envs" --seconds "$b2b" --hz 1000
  done
done
python3 "$scripts/ambient.py" > "$out/ambient-end.json"
echo "done in $(( $(date +%s) - held_at )) s"
