#!/usr/bin/env bash
# Takes one batch of the P1 measurements under the measuring lock.
#
# The machine is a desktop in use, shared with other measuring tasks. The protocol:
#   - a lock file of another task that is younger than 30 minutes means "do not start";
#   - take the lock as soon as there is none (without waiting for a quiet machine), then wait
#     until no cargo or rustc process has existed for 30 seconds and the package is at or
#     below 85 °C (the desktop idles warm);
#   - run one batch of at most 20 minutes, release the lock at once, and leave at least three
#     minutes before the next batch;
#   - store the ambient conditions at the start and at the end of the batch;
#   - every figure is taken three times (median and spread are computed by summarize.py).
#
# usage: measure.sh <out dir> <batch>        batch: headless | nested | variants | text | round | h2 | h2full
#                                             | suite-2d | suite-mix | hz (the workload suite, paced
#                                             and back to back; H1 at 60, 120 and 144 Hz)
#                                             | h1prof (H1's GPU time by part) | startup (cold, warm)
#                                             | deadline (fence deadlines on and off, 60 and 120 Hz)
#                                             | programs (program windows at their own pace, 60 Hz)
#                                             | statics (1, 10, 50 windows; OLD_BIN before/after)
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

# Take the lock with the shared helper (07-workstreams.md §4: it waits until the lock has been
# free for two minutes, so builds get their turn), or adopt ours if it is already held; release it
# with the helper at the end. One hold lasts at most 20 minutes: batch the runs within it.
if ! { [ -e "$lock" ] && grep -q "^$mine" "$lock"; }; then
  "$tools/take-lock.sh" render "lince-stage proof, batch $batch"
fi
trap '"$tools/release-lock.sh" render' EXIT INT TERM
echo "lock held $(date +%T)"

# Quiet enough to measure: the shared rule (no rustc, no other workstream's test binary for
# 30 s). No temperature gate: the package temperature and the clocks are recorded with every
# figure instead. After 10 minutes without quiet, measure anyway, labelled with what was running
# before and after (07-workstreams.md §4).
busy_now() {  # compilers and other workstreams' programs running now, one per line
  pgrep -a rustc 2>/dev/null | cut -c1-160
  for p in /proc/[0-9]*; do
    exe=$(readlink "$p/exe" 2>/dev/null) || continue
    case "$exe" in /home/user/git/lince-social/lince/target/next-render/*) ;; /home/user/git/lince-social/lince/target/next-*) echo "$exe";; esac
  done
}
quiet=yes
if ! bash "$tools/wait-quiet.sh" render 10; then
  quiet=no
  echo "no quiet 30 s in 10 minutes: measuring anyway, labelled"
fi
start=$(date +%s)
echo "measuring from $(date +%T) (quiet: $quiet)"
tag=$(echo "$batch" | tr " " "+")
python3 "$scripts/ambient.py" > "$out/$tag-ambient-start.json"
{ echo "quiet: $quiet"; echo "busy at start:"; busy_now; } > "$out/$tag-busy.txt"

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

# A watcher on the kernel log stops a run at the first GPU hang (the H2 incident of 24 November):
# armed around every run of the suite batches.
watch_start() {
  : > "$out/hang.txt"
  ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin" ) & watcher=$!
}
watch_stop() {
  pkill -P $watcher 2>/dev/null; kill $watcher 2>/dev/null
  if [ -s "$out/hang.txt" ]; then
    echo "GPU HANG at $(date +%T): $(cat "$out/hang.txt")"; hung=1
  fi
}
hung=0
wrun() {  # wrun <name> <scenario and options...>: a run with the hang watcher armed
  [ "$hung" = 0 ] || return 0
  watch_start; run "$@"; watch_stop
}

# A list of batches ("h1prof deadline") runs them one after the other under one hold of the lock.
for b in $batch; do
for rep in 1 2 3; do
  rec=""
  [ "$hung" = 0 ] || break
  case $b in
    suite-2d)
      # The 2D workloads, each paced at 60 Hz and unpaced (frames back to back, DR-29: the
      # headroom). Pans and zooms are driven by traced pointer input, so the latency split is
      # recorded.
      wrun "s-idle-$rep" idle --seconds 8
      wrun "s-h1-$rep" h1-synthetic --seconds 15
      wrun "s-h1-b2b-$rep" h1-synthetic --seconds 8 --unpaced
      wrun "s-pan-$rep" pan --seconds 15 --pointer 500
      wrun "s-pan-b2b-$rep" pan --seconds 8 --unpaced --pointer 500
      wrun "s-zoom-$rep" zoom --seconds 15
      wrun "s-zoom-b2b-$rep" zoom --seconds 10 --unpaced
      wrun "s-typing-$rep" typing --seconds 15
      wrun "s-text-$rep" pan --one-output --zoom 0.42 --body-lines 3 --seconds 15
      wrun "s-text-b2b-$rep" pan --one-output --zoom 0.42 --body-lines 3 --seconds 8 --unpaced
      ;;
    suite-mix)
      # Many pictures; program windows (three ordinary, one slow on the GPU) beside H1; H2.
      wrun "s-images-$rep" images --seconds 15
      wrun "s-images-b2b-$rep" images --seconds 8 --unpaced
      wrun "s-programs-$rep" h1-synthetic --seconds 15 --producer normal --producers 3
      wrun "s-programs-b2b-$rep" h1-synthetic --seconds 8 --unpaced --producer normal --producers 3
      wrun "s-slow-program-$rep" h1-synthetic --seconds 15 --producer slow
      wrun "s-h2-$rep" h2 --seconds 20
      wrun "s-h2-b2b-$rep" h2 --seconds 8 --unpaced
      ;;
    h1prof)
      # Where H1's GPU time goes: back to back (the GPU at its full clock) with each part taken
      # away in turn — the grid's lines, the arrows, the labels — and the grid alone.
      wrun "p-full-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output
      wrun "p-nogrid-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output --no-grid
      wrun "p-noedges-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output --edges 0
      wrun "p-notext-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output --text-mode none
      wrun "p-gridonly-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output --items 0 --edges 0
      wrun "p-flatonly-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output --items 0 --edges 0 --no-grid
      ;;
    startup)
      # Start-up to the first frame: cold (no driver shader cache, no pipeline cache), then with
      # the persisted pipeline cache alone, then with both caches warm.
      cache=$out/pipelines.bin; rm -f "$cache"
      MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_PIPELINE_CACHE=off run "st-cold-$rep" startup --one-output
      MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_PIPELINE_CACHE=$cache run "st-fill-$rep" startup --one-output
      MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_PIPELINE_CACHE=$cache run "st-ours-$rep" startup --one-output
      LINCE_STAGE_PIPELINE_CACHE=off run "st-mesa-$rep" startup --one-output
      LINCE_STAGE_PIPELINE_CACHE=$cache run "st-both-$rep" startup --one-output
      ;;
    h1ab)
      # Before and after a change, interleaved under the same conditions: OLD_BIN is the binary
      # before it (render's DR-28: edges as shaft and head, glyphs culled before their path).
      old=${OLD_BIN:?OLD_BIN: the binary before the change}
      bin=$old wrun "ab-old-b2b-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output
      wrun "ab-new-b2b-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output
      bin=$old wrun "ab-old-120-$rep" h1-synthetic --seconds 10 --hz 120 --one-output
      wrun "ab-new-120-$rep" h1-synthetic --seconds 10 --hz 120 --one-output
      wrun "ab-gridonly-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output --items 0 --edges 0
      wrun "ab-flatonly-$rep" h1-synthetic --seconds 6 --hz 1000 --one-output --items 0 --edges 0 --no-grid
      ;;
    statics)
      # The Stage's cost per program frame beside 1, 10 and 50 windows (the Compositor's audit,
      # item 3): one program at its own pace and 0, 9 or 49 still windows, the canvas idle, 60 Hz;
      # OLD_BIN is the binary before the per-surface lists, interleaved with the new one.
      old=${OLD_BIN:?OLD_BIN: the binary before the change}
      for k in 0 9 49; do
        bin=$old wrun "st-old-$((k + 1))-$rep" program --seconds 8 --one-output --static-windows $k
        wrun "st-new-$((k + 1))-$rep" program --seconds 8 --one-output --static-windows $k
      done
      ;;
    programs)
      # Program windows at their own pace at 60 Hz (they draw on their frame callbacks): one
      # 480x270 window with the canvas idle, panned, and moving (H1); three while panned; one
      # fullscreen (composed: the headless host has no display planes). The program's frames
      # shown per second and their intervals, commit-to-shown latency, and the Stage's CPU and GPU
      # per program frame.
      wrun "pg-one-idle-$rep" program --seconds 10 --one-output
      wrun "pg-one-pan-$rep" program --seconds 10 --one-output --canvas pan
      wrun "pg-one-h1-$rep" program --seconds 10 --one-output --canvas h1
      wrun "pg-three-pan-$rep" program --seconds 10 --one-output --producers 3 --canvas pan
      wrun "pg-full-idle-$rep" program --seconds 10 --one-output --program-size full
      ;;
    h1ab2)
      # The class-specialised pipelines and the half-pixel shaft (DR-30, DR-28) against OLD_BIN
      # (the edge split alone), interleaved; the new binary with only its vertex work (a one-pixel
      # scissor, LINCE_STAGE_PROBE_VERTEX=1); and the background alone, panned.
      old=${OLD_BIN:?OLD_BIN: the binary before the change}
      bin=$old wrun "c-old-unp-$rep" h1-synthetic --seconds 6 --unpaced --one-output
      wrun "c-new-unp-$rep" h1-synthetic --seconds 6 --unpaced --one-output
      bin=$old wrun "c-old-60-$rep" h1-synthetic --seconds 10 --one-output
      wrun "c-new-60-$rep" h1-synthetic --seconds 10 --one-output
      LINCE_STAGE_PROBE_VERTEX=1 wrun "c-vtx-$rep" h1-synthetic --seconds 6 --unpaced --one-output
      wrun "c-gridonly-$rep" pan --seconds 6 --unpaced --one-output --items 0 --edges 0
      wrun "c-flatonly-$rep" pan --seconds 6 --unpaced --one-output --items 0 --edges 0 --no-grid
      ;;
    deadline)
      # The frame's vblank as a deadline on its fence (DR-25) against none: H1 paced at 60 and
      # 120 Hz (the GPU's clock follows its duty unless the driver is told when work is due).
      LINCE_STAGE_FENCE_DEADLINE=off wrun "dl-off-60-$rep" h1-synthetic --seconds 12
      wrun "dl-on-60-$rep" h1-synthetic --seconds 12
      LINCE_STAGE_FENCE_DEADLINE=off wrun "dl-off-120-$rep" h1-synthetic --seconds 12 --hz 120
      wrun "dl-on-120-$rep" h1-synthetic --seconds 12 --hz 120
      ;;
    hz)
      # H1 paced at the high refresh rates (C10's budgets at 120 and 144 Hz), and unpaced (frames
      # back to back, DR-29: the headroom).
      wrun "hz-h1-60-$rep" h1-synthetic --seconds 12
      wrun "hz-h1-120-$rep" h1-synthetic --seconds 12 --hz 120
      wrun "hz-h1-144-$rep" h1-synthetic --seconds 12 --hz 144
      wrun "hz-h1-unpaced-$rep" h1-synthetic --seconds 8 --unpaced
      ;;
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
      # The whole 60 s H2 path, paced, then back to back if that was clean, three times. A watcher
      # on the kernel log stops the batch at the first GPU hang, so a regression costs one reset.
      ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin h2" ) & watcher=$!
      rec=""; [ "$rep" = 1 ] && rec="--records $out/h2full-records.json"
      run "h2full-paced-$rep" h2 --seconds 58 $rec
      pkill -P $watcher 2>/dev/null; kill $watcher 2>/dev/null
      if [ -s "$out/hang.txt" ]; then
        echo "GPU HANG during the paced run at $(date +%T): $(cat "$out/hang.txt")"; break
      fi
      ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin h2" ) & watcher=$!
      run "h2full-b2b-$rep" h2 --seconds 8 --hz 1000
      pkill -P $watcher 2>/dev/null; kill $watcher 2>/dev/null
      if [ -s "$out/hang.txt" ]; then
        echo "GPU HANG during the back-to-back run at $(date +%T): $(cat "$out/hang.txt")"; break
      fi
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
    *) echo "unknown batch $b"; exit 2 ;;
  esac
done
done
python3 "$scripts/ambient.py" > "$out/$tag-ambient-end.json"
{ echo "busy at end:"; busy_now; } >> "$out/$tag-busy.txt"
rm -f "$lock"; trap - EXIT INT TERM
echo "lock released $(date +%T) after $(( $(date +%s) - start ))s of measuring"
