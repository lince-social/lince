#!/usr/bin/env bash
# Measures the first window of lince-next under the measuring lock (07-workstreams.md §4).
#
#   - a lock file of another task younger than 30 minutes means "wait";
#   - take the lock (kept until the end), then wait for quiet with the shared tools/wait-quiet.sh
#     and for the package to be below 65 °C;
#   - three runs of each scripted workload (built cards: pan, zoom, drag, idle; H1: layout, held
#     drag while panning, settling), with the ambient conditions and the clocks of each; release
#     the lock at once.
#
# usage: measure-window.sh <path to lince-next> <output dir> [extra window options...]
set -u
bin=$1; out=$2; shift 2
root=$(cd "$(dirname "$0")/../../.." && pwd)
scripts=$(cd "$(dirname "$0")" && pwd)
lock=$root/target/.measuring.lock
mkdir -p "$out"

# A lock is another workstream's when the first workstream name in its text is not ours (the
# shared guard's rule): wait while one younger than 30 minutes exists (at most 45 minutes).
owner() { grep -oiE 'stage|content|dynamics|backend|program|compositor|world|boards' "$lock" 2>/dev/null | head -n 1 | tr 'A-Z' 'a-z'; }
waited_lock=0
while [ -e "$lock" ] && [ "$(owner)" != program ] \
      && [ $(( $(date +%s) - $(stat -c %Y "$lock" 2>/dev/null || date +%s) )) -lt 1800 ]; do
  [ "$waited_lock" -eq 0 ] && echo "waiting for the measuring lock: $(tr '\n' ' ' < "$lock")"
  sleep 5; waited_lock=$((waited_lock + 5))
  if [ "$waited_lock" -gt 2700 ]; then echo "gave up waiting for the lock"; exit 2; fi
done
printf 'workstream=program %s first window (pid %s)\n' "$(date -Iseconds)" "$$" > "$lock"
trap 'rm -f "$lock"' EXIT

# Quiet: no compile and no other workstream's test binary for 30 s (the shared tool); then the
# package below 65 °C. The lock is kept throughout.
"$root/.agents/reports/interface-architecture/tools/wait-quiet.sh" program 20 || { echo "the machine did not go quiet in 20 minutes; the lock is kept for main to decide"; trap - EXIT; exit 3; }
pkg=$(for z in /sys/class/thermal/thermal_zone*; do [ "$(cat "$z/type" 2>/dev/null)" = x86_pkg_temp ] && echo "$z/temp"; done | head -1)
waited=0
while [ "$(cat "${pkg:-/dev/null}" 2>/dev/null || echo 0)" -gt 65000 ] && [ "$waited" -lt 300 ]; do sleep 1; waited=$((waited + 1)); done
echo "measuring from $(date +%T) (waited ${waited}s)"

card=$(ls -d /sys/class/drm/card[0-9] 2>/dev/null | head -1)
sample_clocks() {
  while :; do
    echo "$(cat "$card/gt_act_freq_mhz" 2>/dev/null) $(cat /sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_cur_freq | awk '{ s += $1 } END { printf "%d", s / NR / 1000 }')"
    sleep 0.25
  done
}
# Two workloads, three runs each: built cards at zoom 1 (pan, zoom, drag), and H1 (the 1,000
# cards moving under the graph layout, a held card dragged while the canvas pans).
for variant in cards h1; do
  extra=()
  [ "$variant" = h1 ] && extra=(--physics)
  for rep in 1 2 3; do
    sample_clocks > "$out/$variant-$rep.clocks" & sampler=$!
    "$scripts/window.sh" "$bin" "$out/$variant-$rep.json" -- "${extra[@]}" "$@"
    code=$?
    kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
    echo "$variant-$rep: exit $code ($(date +%T))"
  done
done
