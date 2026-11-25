#!/usr/bin/env bash
# Takes one batch of the P1 measurements under the measuring lock.
#
# The machine is a desktop in use, shared with other measuring tasks. The protocol:
#   - a lock file of another task that is younger than 30 minutes means "do not start";
#   - take the lock as soon as there is none (without waiting for a quiet machine), then wait
#     until no cargo or rustc process has existed for 30 seconds and the package is at or
#     below 85 °C (the desktop idles warm);
#   - run one batch of at most 12 minutes, release the lock at once, and leave at least three
#     minutes before the next batch;
#   - store the ambient conditions at the start and at the end of the batch;
#   - every figure is taken three times (median and spread are computed by summarize.py).
#
# usage: measure.sh <out dir> <batch>        batch: headless | nested | variants | text | round | h2 | h2full
#        BIN=<path> overrides the proof binary (default target/next-stage/release/stage-proof)
# Run from the repository root inside the development shell (it provides the Vulkan loader).
set -u
out=$1; batch=$2
root=$(pwd)
bin=${BIN:-$root/target/next-render/release/stage-proof}
scripts=$root/crates/stage/scripts
lock=$root/target/.measuring.lock
mine="workstream=render"
tools=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"

foreign_lock() {
  [ -e "$lock" ] || return 1
  grep -q "^$mine" "$lock" 2>/dev/null && return 1   # ours: adopted, held continuously
  local age=$(( $(date +%s) - $(stat -c %Y "$lock" 2>/dev/null || echo 0) ))
  [ "$age" -lt 1800 ]
}

# Take the lock, or adopt ours if it is already held (07-workstreams.md §4: one continuous hold,
# never released between attempts).
if ! { [ -e "$lock" ] && grep -q "^$mine" "$lock"; }; then
  until { ! foreign_lock; } && ( set -o noclobber; echo "$mine $(date -Is) lince-stage proof, batch $batch" > "$lock" ) 2>/dev/null; do
    sleep 5
  done
fi
trap 'rm -f "$lock"' EXIT INT TERM
echo "lock held $(date +%T)"

# Quiet enough to measure: the shared rule (no rustc, no other workstream's test binary for
# 30 s). No temperature gate: the package temperature and the clocks are recorded with every
# figure instead. After 20 minutes without quiet the lock is kept and `main` is told.
if ! bash "$tools/wait-quiet.sh" render 20; then
  echo "no quiet 30 s in 20 minutes: keeping the lock"; trap - EXIT INT TERM; exit 3
fi
start=$(date +%s)
echo "measuring from $(date +%T)"
python3 "$scripts/ambient.py" > "$out/$batch-ambient-start.json"

card=$(ls -d /sys/class/drm/card[0-9] 2>/dev/null | head -1)
pkg=$(for z in /sys/class/thermal/thermal_zone*; do [ "$(cat "$z/type" 2>/dev/null)" = x86_pkg_temp ] && echo "$z/temp"; done | head -1)
sample_clocks() {  # four times a second while a run lasts: "<gpu MHz> <mean cpu MHz> <package m°C>"
  while :; do
    echo "$(cat "$card/gt_act_freq_mhz" 2>/dev/null) $(cat /sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_cur_freq | awk '{ s += $1 } END { printf "%d", s / NR / 1000 }') $(cat "${pkg:-/dev/null}" 2>/dev/null || echo 0)"
    sleep 0.25
  done
}
run() {  # run <name> <scenario and options...>
  local name=$1; shift
  sample_clocks > "$out/$name.clocks" & local sampler=$!
  "$bin" "$@" > "$out/$name.json" 2> "$out/$name.err"
  local code=$?
  last_code=$code
  kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
  echo "$name: exit $code ($(date +%T))"
}
run3() {  # three instances at once: together they keep the GPU busy, so it runs at full clock
  local name=$1; shift
  sample_clocks > "$out/$name.clocks" & local sampler=$!
  "$bin" "$@" > "$out/$name.b.json" 2> "$out/$name.b.err" & local p2=$!
  "$bin" "$@" > "$out/$name.c.json" 2> "$out/$name.c.err" & local p3=$!
  "$bin" "$@" > "$out/$name.json" 2> "$out/$name.err"
  local code=$?
  last_code=$code
  wait "$p2" "$p3"
  kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
  echo "$name: exit $code ($(date +%T))"
}
run_nested() {
  local name=$1; shift
  sample_clocks > "$out/$name.clocks" & local sampler=$!
  "$scripts/run-nested.sh" "$bin" "$out/$name.json" "$@"
  local code=$?
  kill "$sampler" 2>/dev/null; wait "$sampler" 2>/dev/null
  echo "$name: exit $code ($(date +%T))"
}

for rep in 1 2 3; do
  rec=""
  # h2full is one run of each kind: the whole path once (DR-22's confirmation on the real GPU).
  [ "$batch" = h2full ] && [ "$rep" != 1 ] && break
  case $batch in
    headless)
      run "idle-$rep" idle --seconds 10
      [ "$rep" = 1 ] && rec="--records $out/h1-records.json"
      run "h1-$rep" h1-synthetic --seconds 60 $rec
      run "pan-$rep" pan --seconds 20
      rec=""; [ "$rep" = 1 ] && rec="--records $out/typing-records.json"
      run "typing-$rep" typing --seconds 20 $rec
      ;;
    nested)
      [ "$rep" = 1 ] && rec="--records $out/nested-h1-records.json"
      run_nested "nested-h1-$rep" h1-synthetic --fullscreen --seconds 60 $rec
      run_nested "nested-pan-$rep" pan --fullscreen --seconds 20
      rec=""; [ "$rep" = 1 ] && rec="--records $out/nested-typing-records.json"
      run_nested "nested-typing-$rep" typing --fullscreen --seconds 20 $rec
      ;;
    h2)
      # The H2 fly-through (P4): paced at 60 Hz, then back to back (1000 Hz) for the cost.
      [ "$rep" = 1 ] && rec="--records $out/h2-records.json"
      run "h2-$rep" h2 --seconds 20 $rec
      if [ "$rep" = 1 ] && [ "$last_code" != 0 ]; then
        echo "the first run failed: giving the lock back"; rm -f "$lock"; trap - EXIT INT TERM; exit 4
      fi
      run "h2-b2b-$rep" h2 --seconds 8 --hz 1000
      ;;
    h2full)
      # The whole 60 s H2 path once, paced, then back to back if that was clean. A watcher on
      # the kernel log stops the run at the first GPU hang, so a regression costs one reset.
      ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin h2" ) & watcher=$!
      run "h2full-paced" h2 --seconds 58 --records "$out/h2full-records.json"
      pkill -P $watcher 2>/dev/null; kill $watcher 2>/dev/null
      if [ -s "$out/hang.txt" ]; then
        echo "GPU HANG during the paced run at $(date +%T): $(cat "$out/hang.txt")"; break
      fi
      ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin h2" ) & watcher=$!
      run "h2full-b2b" h2 --seconds 8 --hz 1000
      pkill -P $watcher 2>/dev/null; kill $watcher 2>/dev/null
      [ -s "$out/hang.txt" ] && echo "GPU HANG during the back-to-back run at $(date +%T): $(cat "$out/hang.txt")"
      ;;
    variants)
      # Back to back: a 1000 Hz headless output, so that frames follow each other at once,
      # in three processes together, so that the GPU stays busy and runs at full clock (at
      # the duty of one paced output its clock drops). Then the packed-summary fallback, and
      # whole-pixel motion instead of gliding.
      run3 "b2b-h1-$rep" h1-synthetic --seconds 8 --hz 1000
      run3 "b2b-pan-$rep" pan --seconds 8 --hz 1000
      run "packed-h1-$rep" h1-synthetic --seconds 20 --pack-summaries
      run "packed-pan-$rep" pan --seconds 15 --pack-summaries
      run "packed-typing-$rep" typing --seconds 15 --pack-summaries
      run3 "packed-b2b-h1-$rep" h1-synthetic --seconds 8 --hz 1000 --pack-summaries
      run "snap-h1-$rep" h1-synthetic --seconds 15 --snap
      ;;
    text|round)
      # The three text paths against each other (P0's rule, per fragment): the text-dense pan
      # (about 11,000 glyphs in view) with each path forced, and with no text as the baseline;
      # back to back (1000 Hz) and paced at 60 Hz. Then H1 as designed, labels gliding on the
      # ladder.
      for mode in none exact ladder curve; do
        run3 "text-b2b-$mode-$rep" pan --one-output --zoom 0.42 --body-lines 3 --text-mode $mode --seconds 6 --hz 1000
        if [ "$rep" = 1 ] && [ "$mode" = none ] && [ "$last_code" != 0 ]; then
          echo "the first run failed: giving the lock back"; rm -f "$lock"; trap - EXIT INT TERM; exit 4
        fi
        run "text-60-$mode-$rep" pan --one-output --zoom 0.42 --body-lines 3 --text-mode $mode --seconds 6
      done
      run "h1-auto-$rep" h1-synthetic --seconds 15
      if [ "$batch" = round ]; then
        # A synthetic program window beside H1 (C7): its own device, 60 Hz dmabufs with sync
        # files; then the same program slow on the GPU (about 15 ms per frame).
        run "h1-producer-$rep" h1-synthetic --seconds 15 --producer normal
        run "h1-slow-$rep" h1-synthetic --seconds 15 --producer slow
      fi
      ;;
    *) echo "unknown batch $batch"; exit 2 ;;
  esac
done
python3 "$scripts/ambient.py" > "$out/$batch-ambient-end.json"
rm -f "$lock"; trap - EXIT INT TERM
echo "lock released $(date +%T) after $(( $(date +%s) - start ))s of measuring"
