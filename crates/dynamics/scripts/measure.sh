#!/usr/bin/env bash
# Runs benchmark configurations (H1, the relation view, spatial piles) under the shared measuring
# lock (07-workstreams.md §4) and records the ambient conditions with every run. Measured runs go
# in a high-weight cgroup scope of their own (CPU weight 1000, no swap), as the other workstreams'
# measured runs do, so builds in their capped slice cannot starve them; a binary's `.tree` file
# (the tree it was built from, written when it was kept) is copied beside the results.
#
#   [RUNS=n] measure.sh <out-dir> <what> <label>=<binary> [args...] [-- <label>=<binary> [args...]] ...
#
# Protocol (07-workstreams.md §4, 25 November evening): take the lock with the shared
# take-lock.sh (it waits until the lock has been free for two minutes since the last release, so
# queued builds get their turn); wait for quiet with the shared wait-quiet.sh (no rustc and no
# other workstream's test binary for 30 s, at most 5 minutes; past that, measure anyway and label
# the runs with what was running); run each configuration three times, round-robin; start no run
# once the hold has lasted 19 minutes (the lock is held at most 20 minutes at a time: split a
# longer session into several calls); release with release-lock.sh, also on interruption.
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TOOLS="$REPO/.agents/reports/interface-architecture/tools"
OUT="$1"; shift
WHAT="$1"; shift
mkdir -p "$OUT"
LOG="$OUT/measure.log"
say() { echo "$(date -Is) $*" | tee -a "$LOG" >&2; }

say "taking the lock: $WHAT"
"$TOOLS/take-lock.sh" dynamics "$WHAT (pid $$)" || { say "could not take the lock"; exit 75; }
TAKEN=$(date +%s)
trap '"$TOOLS/release-lock.sh" dynamics; say "lock released"' EXIT
say "lock taken: $WHAT"

LABEL=quiet
if "$TOOLS/wait-quiet.sh" dynamics 5; then
  say "quiet"
else
  LABEL="under load: $(ps -eo args= | grep -E '^(/[^ ]*/)?rustc |/target/next-' | grep -v next-dynamics | awk '{print $1}' | sort | uniq -c | tr '\n' ';')"
  say "not quiet within 5 minutes; measuring anyway, labelled: $LABEL"
fi
echo "$LABEL" > "$OUT/condition.txt"
START=$(date +%s)
scope=()
if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --scope --quiet --collect true 2>/dev/null; then
  scope=(systemd-run --user --scope --quiet --collect -p CPUWeight=1000 -p MemorySwapMax=0 -p MemoryLow=1G)
fi
echo "measured runs' scope: ${scope[*]:-none}" >> "$OUT/condition.txt"

ambient() {
  local f="$1"
  {
    echo "date: $(date -Is)"
    echo "loadavg: $(cat /proc/loadavg)"
    for z in /sys/class/thermal/thermal_zone*; do [ "$(cat "$z/type")" = x86_pkg_temp ] && echo "package temperature: $(( $(cat "$z/temp") / 1000 )) C"; done
    echo "cpu MHz: $(for c in /sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_cur_freq; do echo -n "$(( $(cat "$c") / 1000 )) "; done)"
    echo "governor: $(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null)"
    local gt; gt=$(ls -d /sys/class/drm/card*/gt/gt0 2>/dev/null | head -1)
    if [ -n "$gt" ]; then
      local r0 r1; r0=$(cat "$gt/rc6_residency_ms"); sleep 1; r1=$(cat "$gt/rc6_residency_ms")
      echo "gpu busy share (1 - rc6 over 1 s): $(( 100 - (r1 - r0) / 10 )) %   gpu MHz: $(cat "$gt/rps_act_freq_mhz")"
    fi
    echo "top cpu users:"; top -b -n 1 -o %CPU | sed -n '7,16p'
  } > "$f"
}

# Configurations: label=binary followed by its arguments, separated by "--".
labels=(); bins=(); argss=()
while [ $# -gt 0 ]; do
  spec="$1"; shift
  args=""
  while [ $# -gt 0 ] && [ "$1" != "--" ]; do args="$args $1"; shift; done
  [ $# -gt 0 ] && shift
  labels+=("${spec%%=*}"); bins+=("${spec#*=}"); argss+=("$args")
done
# Round-robin, so that every configuration sees the same conditions (heat, load). RUNS: how many
# runs per configuration (default 3; 1 when the configurations are seeds of one figure, whose
# spread is the seeds').
n=0
for run in $(seq 1 "${RUNS:-3}"); do
  for k in "${!labels[@]}"; do
    label="${labels[$k]}"; bin="${bins[$k]}"
    if [ $(( $(date +%s) - TAKEN )) -gt 1140 ]; then say "19 minutes held: $label run $run not run"; continue; fi
    ambient "$OUT/$label.run$run.ambient.txt"
    say "$label run $run: $bin${argss[$k]}"
    [ -e "$bin.tree" ] && [ ! -e "$OUT/$label.tree" ] && cp "$bin.tree" "$OUT/$label.tree"
    # shellcheck disable=SC2086
    "${scope[@]}" "$bin" --json ${argss[$k]} > "$OUT/$label.run$run.json" 2> "$OUT/$label.run$run.txt"
    tail -1 "$OUT/$label.run$run.txt" | tee -a "$LOG" >&2
    n=$((n + 1))
  done
done
say "$n runs in $(( $(date +%s) - START )) s"
