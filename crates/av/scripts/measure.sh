#!/usr/bin/env bash
# Measures what sources cost while they play, under the shared measuring lock (07-workstreams.md
# §4): the `measure` example (built beforehand with
# `crates/av/scripts/cargo.sh build -p lince-av --profile fast --example measure`), three runs.
#
# Takes the lock with tools/take-lock.sh (it waits for the gap after the last release and never
# steals), waits for quiet with tools/wait-quiet.sh, records the ambient conditions before each
# run, releases the lock with tools/release-lock.sh. The measured binary runs directly, at normal
# priority, inside the development shell (it starts `ffmpeg`). Output:
# target/next-media/measure/<time>/. No sound is played and no camera or microphone is opened.
#
#   measure.sh          the sources alone, the Stage's side played in plain memory (`measure`)
#   measure.sh stage    the real Stage on the headless host of the GPU (`measure_stage`): every
#                       run under tools/hang-watch.sh, the Stage's caches in the session's
#                       temporary directory
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TOOLS="$REPO/.agents/reports/interface-architecture/tools"
WHAT="${1:-sources}"
case "$WHAT" in
  stage) EXAMPLE=measure_stage; WATCH=("$TOOLS/hang-watch.sh") ;;
  *) EXAMPLE=measure; WATCH=() ;;
esac
BIN="${BIN:-$REPO/target/next-media/fast/examples/$EXAMPLE}"
OUT="$REPO/target/next-media/measure/$(date +%Y%m%d-%H%M%S)-$WHAT"
[ -x "$BIN" ] || { echo "build the example first" >&2; exit 2; }
mkdir -p "$OUT/media"
cp "$BIN.tree" "$OUT/tree.txt" 2>/dev/null || true
export LINCE_STAGE_CACHE_DIR="${LINCE_STAGE_CACHE_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache}"
"$TOOLS/take-lock.sh" media "measure: what media sources cost ($WHAT; lince-av)" || exit 75
trap '"$TOOLS/release-lock.sh" media' EXIT
LABEL="quiet"
"$TOOLS/wait-quiet.sh" media "${MEASURE_QUIET_MAX:-10}" || LABEL="${MEASURE_LABEL:-not quiet: other work running}"
echo "conditions: $LABEL" > "$OUT/label.txt"
ambient() {
  echo "date: $(date -Is)"
  echo "loadavg: $(cat /proc/loadavg)"
  for z in /sys/class/thermal/thermal_zone*; do [ "$(cat "$z/type" 2>/dev/null)" = x86_pkg_temp ] && echo "package temperature: $(( $(cat "$z/temp") / 1000 )) C"; done
  echo "cpu MHz: $(for c in /sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_cur_freq; do echo -n "$(( $(cat "$c") / 1000 )) "; done)"
  local gt; gt=$(ls -d /sys/class/drm/card*/gt/gt0 2>/dev/null | head -1)
  if [ -n "$gt" ]; then
    local r0 r1; r0=$(cat "$gt/rc6_residency_ms"); sleep 1; r1=$(cat "$gt/rc6_residency_ms")
    echo "gpu busy share (1 - rc6 over 1 s): $(( 100 - (r1 - r0) / 10 )) %   gpu MHz: $(cat "$gt/rps_act_freq_mhz")"
  fi
  echo "top cpu users:"; top -b -n 1 -o %CPU | sed -n '7,14p'
}
cd "$REPO"
for run in 1 2 3; do
  { echo "label: $LABEL"; ambient; } > "$OUT/run$run.ambient.txt"
  nix develop .#interface -c env MEASURE_SECONDS="${MEASURE_SECONDS:-6}" "${WATCH[@]}" "$BIN" "$OUT/media" > "$OUT/run$run.txt" 2> "$OUT/run$run.err"
  echo "run $run exit $?" >> "$OUT/run$run.err"
  echo "run $run done" >&2
done
rm -rf "$OUT/media"
echo "$OUT"
