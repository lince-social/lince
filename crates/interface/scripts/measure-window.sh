#!/usr/bin/env bash
# Measures the first window of lince-interface under the measuring lock (07-workstreams.md §4).
#
#   - take the lock with the shared tools/take-lock.sh (it waits until the lock has been free for
#     two minutes; hold it at most 20 minutes), then wait for quiet with the shared tools/wait-quiet.sh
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
# A terminal (P-33) is `terminal`: a line typed (each key to the frame drawing its echo) and a
# flood of output.
#
# usage: [VARIANTS="cards h1 cards-b2b h1-b2b cards-load-off cards-load-on terminal editor images"] measure-window.sh <path to lince-interface> <output dir> [extra window options...]
set -u
bin=$1; out=$2; shift 2
root=$(cd "$(dirname "$0")/../../.." && pwd)
scripts=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"

# The lock is taken and released only with the shared helpers (07 §4): take-lock.sh waits until
# it has been free for two minutes since the last release, so builds queued behind the previous
# measurer get their turn; hold it at most 20 minutes (VARIANTS sized to fit).
"$root/.agents/reports/interface-architecture/tools/take-lock.sh" program "first window: ${VARIANTS:-cards h1 h1-b2b} (pid $$)"
trap '"$root/.agents/reports/interface-architecture/tools/release-lock.sh" program' EXIT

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
data=${LINCE_INTERFACE_DATA:-${XDG_DATA_HOME:-$HOME/.local/share}/lince-interface/dev}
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
      # A shell in a terminal on the canvas (P-33): a line typed, then `seq 1 100000`.
      terminal) extra=(--no-script --terminal --compositor) ;;
      # A 100,000-line document in a code editor: scrolled, then typed into (a text-heavy view).
      editor) extra=(--no-script --editor) ;;
      # 100 pictures fetched through the adapter (scripts/make-pictures.py writes them first).
      images) extra=(--no-script --images 100) ;;
    esac
    # A run with a phase whose frames the host compositor never showed (another window took the
    # column: its frames flip after the host's timeout, P-34) measured nothing there: it is kept
    # as <run>.void<k>.json and run again, at most twice.
    for attempt in 1 2 3; do
      sample_clocks > "$out/$variant-$rep.clocks" & sampler=$!
      "$scripts/window.sh" "$bin" "$out/$variant-$rep.json" "${pre[@]}" -- "${extra[@]}" "$@"
      code=$?
      kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
      # The GPU hang watcher (window.sh) stopped the run: the batch stops at once.
      if [ "$code" = 99 ]; then
        echo "GPU HANG during $variant-$rep: the batch stops ($(date +%T))" | tee -a "$out/GPU-HANG"
        restore_scene
        exit 99
      fi
      restore_scene
      void=$(python3 -c 'import json, sys; print(" ".join(json.load(open(sys.argv[1])).get("void_phases") or []))' "$out/$variant-$rep.json" 2>/dev/null)
      echo "$variant-$rep: exit $code ($(date +%T))${void:+, void phases: $void}"
      [ -z "$void" ] && break
      for f in "$out/$variant-$rep".*; do
        case "$f" in *.void*) ;; *) mv "$f" "${f/$variant-$rep./$variant-$rep.void$attempt.}" ;; esac
      done
    done
  done
done
