#!/usr/bin/env bash
# Measures the Life tools under the shared measuring lock (07-workstreams.md §4): Content time per
# event and computations per event, from the `measure` example (built beforehand with
# `crates/tools-life/scripts/cargo.sh build -p lince-tools-life --profile fast --example measure`).
#
# Takes the lock with tools/take-lock.sh (it waits for the gap after the last release and never
# steals), waits for quiet with tools/wait-quiet.sh, runs the example three times with the ambient
# conditions recorded before each run, releases the lock with tools/release-lock.sh. The hold is a
# few minutes. Output: target/next-life/measure/<time>/. The measured binary runs directly, at
# normal priority (never through a guard), and records the tree it was built from beside it.
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TOOLS="$REPO/.agents/reports/interface-architecture/tools"
# BIN: the measured binary (default: the shared tree's build; a snapshot's: target/next-life-snap/fast/examples/measure).
BIN="${BIN:-$REPO/target/next-life/fast/examples/measure}"
OUT="$REPO/target/next-life/measure/$(date +%Y%m%d-%H%M%S)"
[ -x "$BIN" ] || [ "${ONLY_LIVE:-0}" = 1 ] || { echo "build the example first" >&2; exit 2; }
mkdir -p "$OUT"
cp "$BIN.tree" "$OUT/tree.txt" 2>/dev/null || true
"$TOOLS/take-lock.sh" life "measure: Content time per event of the Time Castle and the Karma Castle" || exit 75
trap '"$TOOLS/release-lock.sh" life' EXIT
LABEL="quiet"
"$TOOLS/wait-quiet.sh" life "${MEASURE_QUIET_MAX:-10}" || LABEL="${MEASURE_LABEL:-not quiet: other work running}"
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
# ONLY_LIVE=1 skips the example (a hold for the real-Cell tests alone).
if [ "${ONLY_LIVE:-0}" != 1 ]; then
  for run in 1 2 3; do
    { echo "label: $LABEL"; ambient; } > "$OUT/run$run.ambient.txt"
    "$BIN" > "$OUT/run$run.txt" 2>&1
    echo "run $run done" >&2
  done
fi
# LIVE: lince-interface's test binary (a debug build; `cargo test -p lince-interface --bin lince-interface --no-run` with
# ENGINE=1 names it): the castles against a Cell in the test's own directory, three runs under the same hold.
if [ -n "${LIVE:-}" ] && [ -x "$LIVE" ]; then
  for run in 1 2 3; do
    { echo "label: $LABEL"; ambient; } > "$OUT/live$run.ambient.txt"
    # The binary needs the development shell's libraries; the shell's start is outside what the tests time.
    (cd "$REPO" && nix develop .#interface -c "$LIVE" adapter::life::live_tests --nocapture --test-threads=1) > "$OUT/live$run.txt" 2>&1
    echo "live run $run done" >&2
  done
fi
echo "$OUT"
