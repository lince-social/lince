#!/usr/bin/env bash
# Overview's live previews measured under the shared measuring lock (07-workstreams.md §4; EL-51):
# the real Stage on a headless GPU output with Content's real loop (tests/overview_gpu.rs, ignored)
# three times, each under the kernel-log hang watcher, then the stage double's Content time per
# event (examples/measure.rs) three times, each run with its ambient conditions.
#
#   measure-overview.sh <out-dir> <overview_gpu test binary> <measure example binary>
#
# Run inside the development shell. Build both from a clean snapshot of a commit first, and keep
# them with their tree records (target/next-content/bins/<name>-<rev>.tree).
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TOOLS="$REPO/.agents/reports/interface-architecture/tools"
OUT="${1:?usage: measure-overview.sh <out-dir> <gpu test> <measure example>}"
GPU="${2:?gpu test binary}"
EX="${3:?measure example binary}"
mkdir -p "$OUT"
LOG="$OUT/measure.log"
say() { echo "$(date -Is) $*" | tee -a "$LOG" >&2; }
# The Stage's caches in the session's temporary directory, never under the user's home (DR-74).
export LINCE_STAGE_CACHE_DIR=${LINCE_STAGE_CACHE_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache}

say "taking the lock"
"$TOOLS/take-lock.sh" content "Overview's live previews: open and scroll on the GPU, Content time per event (pid $$)" || { say "could not take the lock"; exit 75; }
trap '"$TOOLS/release-lock.sh" content; say "lock released"' EXIT
say "lock taken"
for b in "$GPU" "$EX"; do cp -f "$b.tree" "$OUT/" 2>/dev/null; done
LABEL=quiet
if "$TOOLS/wait-quiet.sh" content 10; then
  say "quiet"
else
  LABEL="under load: $(ps -eo args= | grep -E '^(/[^ ]*/)?rustc |/target/next-' | grep -v next-content | awk '{print $1}' | sort | uniq -c | tr '\n' ';')"
  say "not quiet within 10 minutes; measuring anyway, labelled: $LABEL"
fi
echo "$LABEL" > "$OUT/condition.txt"
START=$(date +%s)

ambient() {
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
  } > "$1"
}

for run in 1 2 3; do
  ambient "$OUT/gpu$run.ambient.txt"
  say "gpu run $run: $GPU"
  "$TOOLS/hang-watch.sh" "$GPU" --ignored --nocapture --test-threads 1 measure_opening_overview_and_scrolling_its_list > "$OUT/gpu$run.txt" 2>&1
  code=$?
  say "gpu run $run: exit $code"
  [ "$code" = 99 ] && { say "GPU hang seen: stopping"; exit 99; }
done
for run in 1 2 3; do
  if [ $(( $(date +%s) - START )) -gt 660 ]; then say "12-minute limit: double run $run not run"; continue; fi
  ambient "$OUT/double$run.ambient.txt"
  say "double run $run: $EX"
  "$EX" > "$OUT/double$run.txt" 2>&1
  say "double run $run: exit $?"
done
say "done in $(( $(date +%s) - START )) s"
