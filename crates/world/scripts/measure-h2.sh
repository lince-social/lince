#!/usr/bin/env bash
# H2 on the Stage for the 3D workstream (07-workstreams.md §4): the 60 s fly-through paced at
# 60 Hz, then back to back, each three times, under the shared measuring lock taken as `world`
# with the shared helpers, the kernel-log hang watcher armed around every run, measured runs in a
# high-weight scope, the ambient conditions recorded at the start and the end. The binary records
# its tree beside it (crates/stage/scripts/keep-bin.sh).
#
#   crates/world/scripts/measure-h2.sh <out dir> <variants...>
#
# A variant is `[<scenario>@]<name>:<environment>`, e.g. `splats:` and
# `nosplats:LINCE_STAGE_SPLATS=off`, or `flat-splats@hold:` beside H2's variants in one hold; runs
# of the variants interleave. BIN=<path> is the stage-proof binary
# (default target/next-world/bins/stage-proof). Run from the repository root inside the
# development shell. SECONDS_PACED (58) sets H2's paced runs, SECONDS_FLAT (10) flat-splats' pan,
# SECONDS_B2B (8) the back-to-back runs (B2B=0 leaves those out), REPS (3) the repetitions;
# SCENARIO (h2) is the scenario of a variant that names none (`flat-splats` for the flat view's
# cached cloud). CLIENTS=1 samples the GPU's clock and every DRM client's engine time beside each
# run (gpu-clients.py, `<run>.clients.json`) and keeps every paced run's frame records
# (`<run>-records.json`); `gpu-spikes.py <records> <clients>` joins them (DW-22). A variant whose
# environment has BIN=<path> runs that binary; HELD=1 when the caller holds the lock already.
set -u
out=${1:?usage: measure-h2.sh <out dir> <variant...>}; shift
[ $# -gt 0 ] || set -- "splats:"
root=$(pwd)
bin=${BIN:-$root/target/next-world/bins/stage-proof}
tools=$root/.agents/reports/interface-architecture/tools
scripts=$root/crates/stage/scripts
paced=${SECONDS_PACED:-58}
flat_s=${SECONDS_FLAT:-10}
b2b=${SECONDS_B2B:-8}
reps=${REPS:-3}
scenario=${SCENARIO:-h2}
mkdir -p "$out"
[ -x "$bin" ] || { echo "no binary at $bin"; exit 2; }
[ -e "$bin.tree" ] && cp "$bin.tree" "$out/binary.tree"

# HELD=1: the caller holds the lock already (one hold for several scripts): neither taken nor
# released here.
if [ "${HELD:-0}" = 1 ]; then
  trap 'systemctl --user stop world-burner 2>/dev/null' EXIT INT TERM
else
  "$tools/take-lock.sh" world "the Stage's 3D scenarios: $*" || { echo "no lock taken: stopping"; exit 3; }
  trap 'systemctl --user stop world-burner 2>/dev/null; "$tools/release-lock.sh" world' EXIT INT TERM
fi
held_at=$(date +%s)
quiet=yes
bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
# BURNER=1: the build slice loaded as by a build during the hold (eight busy loops at nice 19 in
# lince-builds.slice, which the hold caps), started only now that the cap is on.
if [ "${BURNER:-0}" = 1 ]; then
  systemd-run --user --slice=lince-builds.slice --unit=world-burner --quiet --collect -p Nice=19 \
    bash -c 'for i in 1 2 3 4 5 6 7 8; do timeout 1100 sh -c "while :; do :; done" & done; wait' \
    && echo "burner: eight busy loops in lince-builds.slice" >> "$out/busy.txt"
fi
slice=/sys/fs/cgroup/user.slice/user-$(id -u).slice/user@$(id -u).service/lince.slice
echo "lince.slice cpu.idle $(cat $slice/cpu.idle 2>/dev/null), cpu.max $(cat $slice/cpu.max 2>/dev/null); builds slice cpu.max $(cat $slice/lince-builds.slice/cpu.max 2>/dev/null)" >> "$out/busy.txt"
python3 "$scripts/ambient.py" > "$out/ambient-start.json"
scope=()
if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --scope --quiet --collect true 2>/dev/null; then
  scope=(systemd-run --user --scope --quiet --collect -p CPUWeight=1000 -p MemorySwapMax=0 -p MemoryLow=1G)
fi
card=$(ls -d /sys/class/drm/card[0-9] 2>/dev/null | head -1)
hung=0
run() {  # run <name> <scenario> <environment> <stage-proof arguments...>
  local name=$1 scen=$2 envs=$3; shift 3
  [ "$hung" = 0 ] || return 0
  if [ $(( $(date +%s) - held_at )) -ge 1080 ]; then echo "$name: skipped, the hold's 20 minutes are nearly up"; return 0; fi
  : > "$out/hang.txt"
  ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin $scen" ) & local watcher=$!
  ( while :; do echo "$(cat "$card/gt_act_freq_mhz" 2>/dev/null)"; sleep 0.25; done ) > "$out/$name.clocks" & local sampler=$!
  # CLIENTS=1: the GPU's clock and every DRM client's engine time each millisecond, read passively
  # (gpu-clients.py; gpu-spikes.py joins them with the frame records).
  local clients=""
  if [ "${CLIENTS:-0}" = 1 ]; then
    python3 "$root/crates/world/scripts/gpu-clients.py" "$out/$name.clients.json" & clients=$!
  fi
  # A variant whose environment has STRACE=1 runs under strace, its ioctls listed in
  # `<run>.strace` (which waits the process makes on the GPU; its timing is not a measurement).
  local wrap=()
  case " $envs " in *" STRACE=1 "*) wrap=(strace -f -qq -e trace=ioctl -o "$out/$name.strace") ;; esac
  # A variant whose environment has BIN=<path> runs that binary (two builds in one hold).
  local exe=$bin e rest=""
  for e in $envs; do case "$e" in BIN=*) exe=${e#BIN=} ;; *) rest="$rest $e" ;; esac; done
  # shellcheck disable=SC2086
  env $rest "${scope[@]}" "${wrap[@]}" "$exe" "$scen" "$@" > "$out/$name.json" 2> "$out/$name.err"
  echo "$name: exit $? ($(date +%T))"
  kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
  if [ -n "$clients" ]; then kill -TERM "$clients" 2>/dev/null; wait "$clients" 2>/dev/null; fi
  pkill -P "$watcher" 2>/dev/null; kill "$watcher" 2>/dev/null
  if [ -s "$out/hang.txt" ]; then echo "GPU HANG during $name: $(cat "$out/hang.txt")"; hung=1; fi
}
# A variant's scenario, name and environment.
split() {
  case "$1" in *@*) scen=${1%%@*}; v=${1#*@} ;; *) scen=$scenario; v=$1 ;; esac
  name=${v%%:*}; envs=${v#*:}
}
for rep in $(seq 1 "$reps"); do
  for v in "$@"; do
    split "$v"
    secs=$paced; [ "$scen" = flat-splats ] && secs=$flat_s
    # The first run of each variant keeps every frame record (the residency's fill included) and
    # the splat log on standard error.
    rec=""; log=""; [ "$rep" = 1 ] && { rec="--records $out/$name-records.json"; log="LINCE_STAGE_SPLAT_LOG=1"; }
    [ "${CLIENTS:-0}" = 1 ] && rec="--records $out/$name-paced-$rep-records.json"
    # shellcheck disable=SC2086
    run "$name-paced-$rep" "$scen" "$envs $log" --seconds "$secs" $rec
  done
  [ "${B2B:-1}" = 0 ] && continue
  for v in "$@"; do
    split "$v"
    run "$name-b2b-$rep" "$scen" "$envs" --seconds "$b2b" --hz 1000
  done
done
python3 "$scripts/ambient.py" > "$out/ambient-end.json"
echo "done in $(( $(date +%s) - held_at )) s"
