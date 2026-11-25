#!/usr/bin/env bash
# Measures the first window of lince-next under the measuring lock (07-workstreams.md §4).
#
#   - a lock file of another task younger than 30 minutes means "wait";
#   - take the lock (kept until the end), then wait for quiet with the shared tools/wait-quiet.sh
#     (no temperature gate: the temperature is recorded; never quiet in 20 minutes: measured
#     anyway, with what was running in not-quiet.txt);
#   - three runs of each scripted workload (built cards: pan, zoom, drag, idle, local echo; H1:
#     layout, held drag while panning, settling), paced and back to back, with the ambient
#     conditions and the clocks of each; release the lock at once.
#
# The cards are the relation Area's graph cards (P-27): each run waits for the layout to rest,
# at most 40 s per wait, so a run takes up to about 70 s; VARIANTS picks the workloads to keep
# within the lock's 12 minutes (default: cards h1 h1-b2b).
#
# Thread priorities (P-28) are measured with `cards-load-off` and `cards-load-on`: H3 while LOAD
# (default 6) backend threads are kept busy, the priorities off and on.
#
# usage: [VARIANTS="cards h1 cards-b2b h1-b2b cards-load-off cards-load-on"] measure-window.sh <path to lince-next> <output dir> [extra window options...]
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

# Quiet: no compile and no other workstream's test binary for 30 s (the shared tool). The lock
# is kept throughout.
# If it never goes quiet, measure anyway (the shared tool's rule), labelled with what was running.
if ! "$root/.agents/reports/interface-architecture/tools/wait-quiet.sh" program 20; then
  echo "the machine did not go quiet in 20 minutes: measuring anyway"
  { date -Iseconds; ps -eo pid,ni,pcpu,etime,args --sort=-pcpu | head -25; } > "$out/not-quiet.txt"
fi
# No temperature gate (07 §4): the package temperature is recorded with the ambient conditions.
echo "measuring from $(date +%T)"

# Every run starts from the same saved scene: the development scene is copied first and put back
# after each run (a run may save a change: the Stage saves the user's gestures, J-21).
data=${LINCE_NEXT_DATA:-${XDG_DATA_HOME:-$HOME/.local/share}/lince-next/dev}
scene_copy=$out/scene-before
rm -rf "$scene_copy"; cp -a "$data/scene" "$scene_copy"
restore_scene() { rm -rf "$data/scene"; cp -a "$scene_copy" "$data/scene"; }

card=$(ls -d /sys/class/drm/card[0-9] 2>/dev/null | head -1)
sample_clocks() {
  while :; do
    echo "$(cat "$card/gt_act_freq_mhz" 2>/dev/null) $(cat /sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_cur_freq | awk '{ s += $1 } END { printf "%d", s / NR / 1000 }')"
    sleep 0.25
  done
}
# Two workloads, three runs each: built cards at zoom 1 (pan, zoom, drag, local echo), and H1
# (the 1,000 cards moving under the graph layout, a held card dragged while the canvas pans);
# each paced (the nested window at the display's rate) and back to back (a headless output at
# 1000 Hz: frames follow each other at once, which shows their cost and the headroom).
# Runs interleaved (each workload's first run, then each one's second…), so drift in the
# machine's state falls on every workload alike.
for rep in 1 2 3; do
  for variant in ${VARIANTS:-cards h1 h1-b2b}; do
    pre=(); extra=()
    case "$variant" in
      h1) extra=(--physics) ;;
      cards-b2b) extra=(--back-to-back --size 1920x1052) ;;
      h1-b2b) extra=(--physics --back-to-back --size 1920x1052) ;;
      # LOAD backend threads (default 6), each kept busy by a task re-running the relation view's
      # query; more than the machine's CPUs saturates it.
      cards-load-off) pre=(--backend-threads "${LOAD:-6}"); extra=(--backend-load "${LOAD:-6}" --no-priorities) ;;
      cards-load-on) pre=(--backend-threads "${LOAD:-6}"); extra=(--backend-load "${LOAD:-6}") ;;
    esac
    sample_clocks > "$out/$variant-$rep.clocks" & sampler=$!
    "$scripts/window.sh" "$bin" "$out/$variant-$rep.json" "${pre[@]}" -- "${extra[@]}" "$@"
    code=$?
    kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
    restore_scene
    echo "$variant-$rep: exit $code ($(date +%T))"
  done
done
