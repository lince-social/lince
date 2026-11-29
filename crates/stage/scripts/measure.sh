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
#                                             | programs-nested (one program window, nested host)
#                                             | programs-load (one program window alone and beside a
#                                               competing GPU load; LOAD_OLD_BIN before/after)
#                                             | images (suite-mix's pictures rows alone)
#                                             | memory (DR-66: GPU memory by owner and resident
#                                               memory by mapping, typical sessions; MEM_OLD_BIN)
#                                             | livetext (Live text panned at a steady scale, 60 Hz
#                                               and back to back; LT_OLD_BIN before/after DR-50)
#                                             | programs-fast (the program-only frame, FAST_OLD_BIN
#                                               before; with a callback-only commit after each
#                                               buffer, headless and nested)
#                                             | programs-interface (round 12: lince-interface with mpv and with
#                                               Firefox playing the 1080p60 video inside, INTERFACE_OLD_BIN
#                                               before and INTERFACE_BIN after, interleaved, each with its
#                                               own data directory INTERFACE_DATA; the proof's nested
#                                               program with a callback-only commit, WAKE_OLD_BIN
#                                               before; wake-ups per program frame by cause)
#                                             | programs-wakes (DR-59: wake-ups by cause per program
#                                               frame, nested and headless, WAKE_OLD_BIN before; the
#                                               30 s stall check with parent events at 500 Hz)
#                                             | programs-fence (DR-60: the frame fence on the timeline
#                                               against the sync file, FENCE_OLD_BIN before; headless
#                                               and nested, as lince-interface runs)
#                                             | programs-held (DR-61: a buffer not ready at its commit
#                                               looked at again by the latch, HELD_OLD_BIN before;
#                                               wake-ups per program frame, headless and nested)
#                                             | programs-prof (one program window, canvas idle: the
#                                               Stage CPU per program frame, and a perf profile with
#                                               PERF=<perf binary>)
#                                             | programs-ab (program windows, frame callbacks at the
#                                               flip and with the frame, interleaved; also programs
#                                               that draw 8 and 13 ms after their callbacks)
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
# The Stage's caches across runs (render's DR-74) live in the session's temporary directory, never
# under the user's home; the startup batch points each run at its own.
export LINCE_STAGE_CACHE_DIR=${LINCE_STAGE_CACHE_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache}

# Take the lock with the shared helper (07-workstreams.md §4: it waits until the lock has been
# free for two minutes, so builds get their turn), or adopt ours if it is already held; release it
# with the helper at the end. One hold lasts at most 20 minutes: batch the runs within it.
if ! { [ -e "$lock" ] && grep -q "^$mine" "$lock"; }; then
  # Never measure without the lock: a take-lock that was stopped (or failed) ends the batch here.
  "$tools/take-lock.sh" render "lince-stage proof, batch $batch" || { echo "no lock taken: stopping"; exit 3; }
fi
trap '"$tools/release-lock.sh" render' EXIT INT TERM
echo "lock held $(date +%T)"
held_at=$(date +%s)
# A hold lasts at most 20 minutes, the quiet wait included (07 §4): no run starts after 18.
hold_budget=${HOLD_BUDGET_S:-1080}
# Measured runs in a cgroup scope of their own that builds (CPU weight 10) cannot starve, as the
# Program's window.sh runs lince-interface (the coordinator, 26 November).
scope=()
if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --scope --quiet --collect true 2>/dev/null; then
  scope=(systemd-run --user --scope --quiet --collect -p CPUWeight=1000 -p MemorySwapMax=0 -p MemoryLow=1G)
fi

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
if ! bash "$tools/wait-quiet.sh" render 5; then
  quiet=no
  echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"
fi
start=$(date +%s)
echo "measuring from $(date +%T) (quiet: $quiet)"
tag=$(echo "$batch" | tr " " "+")
python3 "$scripts/ambient.py" > "$out/$tag-ambient-start.json"
{ echo "quiet: $quiet"; echo "measured runs' scope: ${scope[*]:-none}"; echo "busy at start:"; busy_now; } > "$out/$tag-busy.txt"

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
  if [ $(( $(date +%s) - held_at )) -ge "$hold_budget" ]; then
    echo "$name: skipped, the hold's 20 minutes are nearly up ($(date +%T))"; return 0
  fi
  sample_clocks > "$out/$name.clocks" & local sampler=$!
  "${scope[@]}" "$bin" "$@" > "$out/$name.json" 2> "$out/$name.err"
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
wrun_nested() {  # the same on the nested host (a window in Niri)
  [ "$hung" = 0 ] || return 0
  watch_start; run_nested "$@"; watch_stop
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
    memory)
      # Render's memory audit (DR-66): GPU memory by owner, the driver's own and resident memory by
      # mapping at the end of each window (`resources.memory.audit_end`), in typical sessions — H1,
      # the pictures, a program window alone (480 × 270), H1 nested (a window in Niri: its
      # swapchain).
      # MEM_OLD_BIN and MEM_MID_BIN: binaries before, run the same way (tags old, mid; new is BIN).
      for which in new mid old; do
        case $which in new) pb=$bin ;; mid) pb=${MEM_MID_BIN:-} ;; old) pb=${MEM_OLD_BIN:-} ;; esac
        [ -n "$pb" ] || continue
        # Binaries before DR-74 keep their pipeline cache at DR-24's default under the user's home
        # unless told a file: they get one in the session's directory.
        if [ "$which" = new ]; then unset LINCE_STAGE_PIPELINE_CACHE; else export LINCE_STAGE_PIPELINE_CACHE=$LINCE_STAGE_CACHE_DIR/stage-pipelines-dr24.bin; fi
        bin=$pb wrun "m-$which-h1-$rep" h1-synthetic --seconds 8 --one-output
        bin=$pb wrun "m-$which-images-$rep" images --seconds 8 --one-output
        bin=$pb wrun "m-$which-program-$rep" program --seconds 8 --one-output
        bin=$pb wrun_nested "m-$which-h1-nested-$rep" h1-synthetic --seconds 8 --one-output
      done
      unset LINCE_STAGE_PIPELINE_CACHE
      ;;
    slab)
      # ANV's slab allocator against plain buffer objects (`ANV_DEBUG=no-slab`), one binary,
      # interleaved: with slabs every batch buffer a frame chains (ANV's command buffers keep only
      # their first one across a reset) is a slab entry, mapped and unmapped each time (render's
      # round 11: four `I915_GEM_MMAP_OFFSET` and eight `munmap` a frame in H1); without, they are
      # pooled. H1 paced (frames, Stage CPU, GPU memory by owner at the end), H1 back to back, the
      # program window alone as lince-interface runs it (`--lean`), and the pictures.
      for v in slab noslab; do
        e=""; [ "$v" = noslab ] && e=no-slab
        ANV_DEBUG=$e wrun "sl-$v-h1-$rep" h1-synthetic --seconds 12 --one-output
        ANV_DEBUG=$e wrun "sl-$v-h1-b2b-$rep" h1-synthetic --seconds 6 --one-output --unpaced
        ANV_DEBUG=$e wrun "sl-$v-program-$rep" program --seconds 10 --one-output --lean
        ANV_DEBUG=$e wrun "sl-$v-images-$rep" images --seconds 8 --one-output
      done
      ;;
    ccs)
      # Images without the driver's compression (`INTEL_DEBUG=noccs`, process-wide: the target too)
      # against with it, one binary, interleaved, without ANV's slabs (DR-79) both: what CCS costs
      # the pictures (64 KiB alignment, a private 4 KiB buffer object each) and what it saves the GPU
      # when they are drawn. H1 (no pictures: the target's share) and the pictures, paced.
      for v in ccs noccs; do
        e=""; [ "$v" = noccs ] && e=noccs
        INTEL_DEBUG=$e ANV_DEBUG=no-slab wrun "cc-$v-h1-$rep" h1-synthetic --seconds 10 --one-output
        INTEL_DEBUG=$e ANV_DEBUG=no-slab wrun "cc-$v-images-$rep" images --seconds 10 --one-output
      done
      ;;
    pictures81)
      # Pictures written by the image worker from the host (render's DR-81) against the copy path
      # (LINCE_STAGE_HOST_COPY=off, one binary) and DR-79's binary (P81_OLD_BIN, given no slab as
      # DR-79 asks): memory, landing time, the worker's CPU per picture, frames. 200 pictures of
      # 256 px, then 24 of 1024 px (5.3 MiB each with their mips: the worker's tiling at size).
      old=${P81_OLD_BIN:?P81_OLD_BIN: the binary of DR-79}
      for scen in "200:256" "24:1024"; do
        tag=${scen/:/x}
        ANV_DEBUG=no-slab bin=$old wrun "p81-old-$tag-$rep" images --seconds 10 --one-output --pictures "$scen"
        LINCE_STAGE_HOST_COPY=off wrun "p81-copy-$tag-$rep" images --seconds 10 --one-output --pictures "$scen"
        wrun "p81-host-$tag-$rep" images --seconds 10 --one-output --pictures "$scen"
      done
      ;;
    livetext15)
      # Live text panned at zoom 1.5 against zoom 1 (main's round 11, item 5; DR-75 made the proof's
      # Live text real Live chunks, exact at any zoom): paced at 60 Hz, then back to back.
      lt=(pan --one-output --body-lines 6 --live-text --pointer 500)
      wrun "lt15-z1-$rep" "${lt[@]}" --zoom 1 --seconds 12
      wrun "lt15-z15-$rep" "${lt[@]}" --zoom 1.5 --seconds 12
      wrun "lt15-z1-b2b-$rep" "${lt[@]}" --zoom 1 --seconds 6 --unpaced
      wrun "lt15-z15-b2b-$rep" "${lt[@]}" --zoom 1.5 --seconds 6 --unpaced
      ;;
    shown81)
      # When the first look is complete — every summary arrived and the outputs idle for the first
      # time, no picture still landing (`bring_up_shown_ms`) — host-written pictures (DR-81) against
      # the copy path, one binary; `bring_up_ms` adds the settle's 0.4 s windows.
      for scen in "200:256" "24:1024"; do
        tag=${scen/:/x}
        LINCE_STAGE_HOST_COPY=off wrun "sh-copy-$tag-$rep" images --seconds 2 --one-output --pictures "$scen"
        wrun "sh-host-$tag-$rep" images --seconds 2 --one-output --pictures "$scen"
      done
      ;;
    images)
      # suite-mix's pictures rows alone (200 distinct pictures of 256 px at zoom 0.42).
      wrun "s-images-$rep" images --seconds 15
      wrun "s-images-b2b-$rep" images --seconds 8 --unpaced
      ;;
    press)
      # A pointer pressing and releasing on the focus card's centre at 10 Hz, 100 times: the latency
      # split's press class (InputClass::Button), headless and nested (a window in Niri).
      wrun "press-$rep" press --one-output
      wrun_nested "press-nested-$rep" press --one-output
      ;;
    livetext)
      # Live text (titles and bodies scaled with the view, not screen-sized) panned in whole
      # pixels at a steady scale — the exact path's case; at rest nothing is drawn at all — at
      # 60 Hz and back to back. LT_OLD_BIN is the binary before DR-50, whose views had no exact
      # context, so Live text drew on the curve path.
      old=${LT_OLD_BIN:?LT_OLD_BIN: the binary before the change}
      lt=(pan --one-output --zoom 1 --body-lines 6 --live-text --pointer 500)
      bin=$old wrun "lt-old-$rep" "${lt[@]}" --seconds 12
      wrun "lt-new-$rep" "${lt[@]}" --seconds 12
      bin=$old wrun "lt-old-b2b-$rep" "${lt[@]}" --seconds 6 --unpaced
      wrun "lt-new-b2b-$rep" "${lt[@]}" --seconds 6 --unpaced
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
      # Start-up to the first frame: cold (no driver shader cache, none of ours), then ours
      # alone (the pipeline cache and, since DR-74, the first frame's SPIR-V), then the driver's
      # alone, then both warm. ST_OLD_BIN: a binary before, run the same way (it ignores what it
      # does not know: the SPIR-V cache, LINCE_STAGE_CACHE_DIR).
      for which in new old; do
        case $which in new) pb=$bin ;; old) pb=${ST_OLD_BIN:-} ;; esac
        [ -n "$pb" ] || continue
        c=$out/cache-$which-$rep; rm -rf "$c"; mkdir -p "$c"
        MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_PIPELINE_CACHE=off LINCE_STAGE_SHADER_CACHE=off bin=$pb wrun "st-$which-cold-$rep" startup --one-output
        MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_CACHE_DIR=$c LINCE_STAGE_PIPELINE_CACHE=$c/pipelines.bin bin=$pb wrun "st-$which-fill-$rep" startup --one-output
        MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_CACHE_DIR=$c LINCE_STAGE_PIPELINE_CACHE=$c/pipelines.bin bin=$pb wrun "st-$which-ours-$rep" startup --one-output
        LINCE_STAGE_PIPELINE_CACHE=off LINCE_STAGE_SHADER_CACHE=off bin=$pb wrun "st-$which-mesa-$rep" startup --one-output
        LINCE_STAGE_CACHE_DIR=$c LINCE_STAGE_PIPELINE_CACHE=$c/pipelines.bin bin=$pb wrun "st-$which-both-$rep" startup --one-output
      done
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
      # ST_OLD_BIN and ST_NEW_BIN override OLD_BIN and BIN for this batch alone; ST_MID_BIN adds a
      # third binary between them (st-mid-*).
      old=${ST_OLD_BIN:-${OLD_BIN:?OLD_BIN: the binary before the change}}
      new=${ST_NEW_BIN:-$bin}
      mid=${ST_MID_BIN:-}
      for k in 0 9 49; do
        bin=$old wrun "st-old-$((k + 1))-$rep" program --seconds 8 --one-output --static-windows $k
        [ -n "$mid" ] && bin=$mid wrun "st-mid-$((k + 1))-$rep" program --seconds 8 --one-output --static-windows $k
        bin=$new wrun "st-new-$((k + 1))-$rep" program --seconds 8 --one-output --static-windows $k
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
    programs-ab)
      # Program windows at their own pace with frame callbacks at the flip (the rule before DR-37,
      # LINCE_STAGE_FRAME_CALLBACKS=flip) and with the frame (DR-37), interleaved, one binary: one
      # window with the canvas idle, panned and moving (H1); three while panned; and one that needs
      # 8 or 13 ms after each callback to draw, while the canvas pans (how much of the refresh a
      # program may use).
      for v in idle pan; do
        LINCE_STAGE_FRAME_CALLBACKS=flip wrun "pa-flip-$v-$rep" program --seconds 10 --one-output --canvas $v
        wrun "pa-frame-$v-$rep" program --seconds 10 --one-output --canvas $v
      done
      LINCE_STAGE_FRAME_CALLBACKS=flip wrun "pa-flip-three-$rep" program --seconds 10 --one-output --producers 3 --canvas pan
      wrun "pa-frame-three-$rep" program --seconds 10 --one-output --producers 3 --canvas pan
      for d in 8 13; do
        LINCE_STAGE_FRAME_CALLBACKS=flip wrun "pa-flip-d$d-$rep" program --seconds 10 --one-output --canvas pan --program-delay $d
        wrun "pa-frame-d$d-$rep" program --seconds 10 --one-output --canvas pan --program-delay $d
      done
      ;;
    programs-load)
      # A program window at its own pace, the canvas idle, alone and beside a competing GPU load (a
      # second proof drawing H1 back to back, as Firefox's video loaded the GPU in the Compositor's
      # harness): the program frames' GPU time and lateness, with LOAD_OLD_BIN (before DR-40) and
      # the binary (after); LOAD_MID_BIN adds a third binary between them (pl-mid-*).
      old=${LOAD_OLD_BIN:-$bin}
      mid=${LOAD_MID_BIN:-}
      for which in old mid new; do
        x=$bin; [ "$which" = old ] && x=$old
        if [ "$which" = mid ]; then [ -n "$mid" ] || continue; x=$mid; fi
        bin=$x wrun "pl-$which-alone-$rep" program --seconds 10 --one-output
        "$x" h1-synthetic --seconds 16 --unpaced --one-output > "$out/pl-$which-hog-$rep.json" 2> /dev/null & hog=$!
        sleep 2
        bin=$x wrun "pl-$which-loaded-$rep" program --seconds 10 --one-output
        kill "$hog" 2> /dev/null; wait "$hog" 2> /dev/null
      done
      ;;
    programs-fast)
      # The program-only frame before and after the fast-path work (FAST_OLD_BIN: the binary
      # before): one 480x270 program at its own pace, the canvas idle, headless, both binaries; then
      # the new one with a callback-only commit after each buffer (Firefox's pattern inside
      # lince-interface, DR-55), headless and on the nested host (a window in Niri).
      # From DR-58 also: the new binary with recorded command buffers off (one binary's split) and
      # as lince-interface runs it (--lean: no GPU clock, no pipeline statistics), and the old binary
      # nested.
      old=${FAST_OLD_BIN:?FAST_OLD_BIN: the binary before}
      bin=$old wrun "pf-old-$rep" program --seconds 10 --one-output
      wrun "pf-new-$rep" program --seconds 10 --one-output
      LINCE_STAGE_FAST_PATH=off wrun "pf-nofast-$rep" program --seconds 10 --one-output
      wrun "pf-lean-$rep" program --seconds 10 --one-output --lean
      wrun "pf-cb-$rep" program --seconds 10 --one-output --program-callback-commit
      bin=$old wrun_nested "pf-old-cb-nested-$rep" program --seconds 10 --one-output --program-callback-commit
      wrun_nested "pf-cb-nested-$rep" program --seconds 10 --one-output --program-callback-commit
      ;;
    programs-wakes)
      # Wake coalescing (render's DR-59), WAKE_OLD_BIN before: what wakes the Stage and its helpers
      # per program frame — a program at its own pace with a callback-only commit after each
      # buffer (Firefox's pattern), the canvas idle, nested and headless, as lince-interface runs
      # (--lean) — and the stall check: 30 s of continuous frames (the canvas panned) beside the
      # program with 500 parent events a second (the present thread's acquisitions must not wait
      # for the Stage's read guard). Summarised by wakes.py.
      old=${WAKE_OLD_BIN:?WAKE_OLD_BIN: the binary before}
      pw=(program --seconds 10 --one-output --program-callback-commit --lean)
      bin=$old wrun_nested "pw-old-$rep" "${pw[@]}"
      wrun_nested "pw-new-$rep" "${pw[@]}"
      bin=$old wrun "pw-old-headless-$rep" "${pw[@]}"
      wrun "pw-new-headless-$rep" "${pw[@]}"
      ps=(program --seconds 30 --one-output --canvas pan --parent-noise 500 --lean)
      bin=$old wrun_nested "pw-old-stress-$rep" "${ps[@]}"
      wrun_nested "pw-new-stress-$rep" "${ps[@]}"
      ;;
    programs-fence)
      # The frame fence on the frames' timeline (render's DR-60), FENCE_OLD_BIN before: a program at
      # its own pace, the canvas idle, as lince-interface runs (--lean), headless and nested (a window in
      # Niri, a callback-only commit after each buffer, Firefox's pattern); the new binary also
      # with LINCE_STAGE_FENCE_WATCH=sync-file (one binary's split). The Stage CPU per program
      # frame and the submit-to-complete time by summarize.py, the wake-ups by wakes.py; system
      # calls per frame by syscalls.sh, outside the lock (strace gives counts, not times).
      # FENCE_NEW_BIN: the binary after, when another batch of the same hold measures BIN.
      old=${FENCE_OLD_BIN:?FENCE_OLD_BIN: the binary before}
      new=${FENCE_NEW_BIN:-$bin}
      pe=(program --seconds 10 --one-output --lean)
      bin=$old wrun "pe-old-$rep" "${pe[@]}"
      bin=$new wrun "pe-new-$rep" "${pe[@]}"
      bin=$new LINCE_STAGE_FENCE_WATCH=sync-file wrun "pe-file-$rep" "${pe[@]}"
      bin=$old wrun_nested "pe-old-nested-$rep" "${pe[@]}" --program-callback-commit
      bin=$new wrun_nested "pe-new-nested-$rep" "${pe[@]}" --program-callback-commit
      bin=$new LINCE_STAGE_FENCE_WATCH=sync-file wrun_nested "pe-file-nested-$rep" "${pe[@]}" --program-callback-commit
      ;;
    programs-interface)
      # Round 12, the wake-ups per program frame inside lince-interface (its gap against Niri): lince-interface
      # through the Program's window.sh (the hang watcher armed, the window kept visible), a
      # program inside it — mpv playing the 1080p60 video, then Firefox playing it windowed —
      # INTERFACE_OLD_BIN before and INTERFACE_BIN after, interleaved; the record carries every Stage
      # counter (2ee940db) and the CPU and wake-ups of every thread. Then the proof's nested
      # program with a callback-only commit after each buffer (Firefox's pattern), WAKE_OLD_BIN
      # before. Summarised by interface-wakes.py.
      nold=${INTERFACE_OLD_BIN:?INTERFACE_OLD_BIN: lince-interface before}; nnew=${INTERFACE_BIN:?INTERFACE_BIN: lince-interface after}
      ndata=${INTERFACE_DATA:?INTERFACE_DATA: lince-interface data directory, never that of the Program}
      nscripts=$root/crates/interface/scripts; media=$root/target/next-runs/media; play=${PLAY_SECONDS:-20}
      if [ -z "${mpv_bin:-}" ]; then
        mpv_bin=$(nix build --no-link --print-out-paths nixpkgs#mpv 2>/dev/null)/bin/mpv
        port=$((20000 + RANDOM % 20000))
        python3 -I "$nscripts/quality-server.py" "$media" "$port" "$out/quality.jsonl" & qserver=$!
        trap '"$tools/release-lock.sh" render; kill $qserver 2>/dev/null' EXIT INT TERM
        sleep 0.5
      fi
      mpv_cmd="$mpv_bin --no-config --audio=no --vo=gpu-next --hwdec=auto-safe --length=$play --scripts=$nscripts/mpv-stats.lua --script-opts=mpvstats-at=$((play - 1)),mpvstats-from=3 --msg-level=all=warn $media/video.mp4"
      ff_profile() {  # a fresh Firefox profile, never the owner's: no first-run pages, no network services
        local p; p=$(mktemp -d "$out/ff-profile.XXXXXX")
        printf '%s\n' 'user_pref("browser.shell.checkDefaultBrowser", false);' 'user_pref("browser.startup.homepage_override.mstone", "ignore");' \
          'user_pref("browser.aboutwelcome.enabled", false);' 'user_pref("datareporting.policy.dataSubmissionEnabled", false);' \
          'user_pref("datareporting.healthreport.uploadEnabled", false);' 'user_pref("toolkit.telemetry.enabled", false);' \
          'user_pref("app.update.enabled", false);' 'user_pref("app.normandy.enabled", false);' \
          'user_pref("browser.safebrowsing.malware.enabled", false);' 'user_pref("browser.safebrowsing.phishing.enabled", false);' \
          'user_pref("extensions.update.enabled", false);' 'user_pref("network.captive-portal-service.enabled", false);' \
          'user_pref("network.connectivity-service.enabled", false);' 'user_pref("services.settings.server", "http://127.0.0.1:1/");' \
          'user_pref("browser.newtabpage.enabled", false);' 'user_pref("media.autoplay.default", 0);' > "$p/user.js"
        echo "$p"
      }
      for which in old new; do
        case $which in old) nb=$nold ;; new) nb=$nnew ;; esac
        name=interface-mpv-$which-$rep
        if [ $(( $(date +%s) - held_at )) -lt "$hold_budget" ]; then
          watch_start
          LINCE_INTERFACE_DATA=$ndata "$nscripts/window.sh" "$nb" "$out/$name.json" -- --no-script --compositor --seconds $((play + 6)) --program "$mpv_cmd"
          echo "$name: exit $? ($(date +%T))"; watch_stop
        fi
        name=interface-firefox-$which-$rep
        if [ $(( $(date +%s) - held_at )) -lt "$hold_budget" ]; then
          pf=$(ff_profile)
          watch_start
          LINCE_INTERFACE_DATA=$ndata "$nscripts/window.sh" "$nb" "$out/$name.json" -- --no-script --compositor --seconds $((play + 10)) \
            --program "MOZ_ENABLE_WAYLAND=1 firefox --profile $pf --no-remote --new-instance 'http://127.0.0.1:$port/video.html?fullscreen=0&run=$name'"
          echo "$name: exit $? ($(date +%T))"; watch_stop
          pkill -f -- "$pf" 2>/dev/null; rm -rf "$pf"
        fi
      done
      if [ -n "${WAKE_OLD_BIN:-}" ]; then
        pw=(program --seconds 10 --one-output --program-callback-commit --lean)
        bin=$WAKE_OLD_BIN wrun_nested "pw-old-$rep" "${pw[@]}"
        wrun_nested "pw-new-$rep" "${pw[@]}"
      fi
      ;;
    programs-held)
      # A program buffer not ready at its commit is looked at again by the next latch (render's
      # DR-61), HELD_OLD_BIN before: wake-ups by cause per program frame (wakes.py) and the Stage
      # CPU per program frame, a program at its own pace with a callback-only commit after each
      # buffer, as lince-interface runs (--lean), nested and headless.
      old=${HELD_OLD_BIN:?HELD_OLD_BIN: the binary before}
      ph=(program --seconds 10 --one-output --program-callback-commit --lean)
      bin=$old wrun_nested "ph-old-nested-$rep" "${ph[@]}"
      wrun_nested "ph-new-nested-$rep" "${ph[@]}"
      bin=$old wrun "ph-old-$rep" "${ph[@]}"
      wrun "ph-new-$rep" "${ph[@]}"
      ;;
    programs-prof)
      # Where a program-only frame's Stage CPU goes (render's queue, item 3): one 480x270 program at
      # its own pace, the canvas idle; three plain runs (Stage CPU per program frame), and in the
      # first repetition one more under perf when PERF names its binary (user-space samples of every
      # thread at 2 kHz with DWARF call graphs; `perf report -i pp-perf.data --comms stage`).
      wrun "pp-$rep" program --seconds 10 --one-output
      if [ "$rep" = 1 ] && [ -n "${PERF:-}" ] && [ "$hung" = 0 ]; then
        watch_start
        "${scope[@]}" "$PERF" record -q -o "$out/pp-perf.data" -e cpu-clock:u -F 2000 --call-graph dwarf,8192 --user-callchains -- "$bin" program --seconds 10 --one-output > "$out/pp-perf.json" 2> "$out/pp-perf.err"
        echo "pp-perf: exit $? ($(date +%T))"
        watch_stop
      fi
      ;;
    programs-nested)
      # One program window at its own pace on the nested host (a window in Niri), the canvas idle
      # and panned: where the CPU of a program frame goes by thread when the Stage presents through
      # the parent's Wayland WSI (the present helper, the event threads), against the headless runs.
      wrun_nested "pn-idle-$rep" program --seconds 10 --one-output
      wrun_nested "pn-pan-$rep" program --seconds 10 --one-output --canvas pan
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
        echo "the first run failed: giving the lock back"; exit 4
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
          echo "the first run failed: giving the lock back"; exit 4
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
# programs-interface's page server.
[ -n "${qserver:-}" ] && kill "$qserver" 2>/dev/null
trap - EXIT INT TERM
"$tools/release-lock.sh" render
echo "lock released $(date +%T) after $(( $(date +%s) - start ))s of measuring"
