#!/usr/bin/env bash
# Measures the boards under the shared measuring lock (07-workstreams.md §4): Content time per
# event and computations per change, from the `measure` example (built beforehand with
# `scripts/cargo.sh build -p lince-tools-boards --profile fast --example measure`).
#
# It refuses while another workstream's lock is younger than 30 minutes; takes the lock in this
# workstream's name; waits for 30 s without compiles or other workstreams' programs
# (tools/wait-quiet.sh); runs the example three times, recording the ambient conditions before
# each run; releases the lock. Output: target/next-boards/measure/<time>/.
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
LOCK="$REPO/target/.measuring.lock"
BIN="$REPO/target/next-boards/fast/examples/measure"
OUT="$REPO/target/next-boards/measure/$(date +%Y%m%d-%H%M%S)"
[ -x "$BIN" ] || { echo "build the example first" >&2; exit 2; }
if [ -e "$LOCK" ] && [ $(( $(date +%s) - $(stat -c %Y "$LOCK") )) -lt 1800 ]; then
  echo "measure: a lock is held: $(head -c 160 "$LOCK")" >&2
  exit 75
fi
( set -o noclobber; printf 'workstream=boards %s measure: Content time per event of the boards\n' "$(date -Is)" > "$LOCK" ) 2>/dev/null || { echo "measure: could not take the lock" >&2; exit 75; }
trap 'rm -f "$LOCK"' EXIT
mkdir -p "$OUT"
# Quiet for 30 s, or after MEASURE_QUIET_MAX minutes (default 10) measure anyway, labelled with
# MEASURE_LABEL (what was running), as `main` asks when another workstream's build cannot be waited out.
LABEL="quiet"
"$REPO/.agents/reports/interface-architecture/tools/wait-quiet.sh" boards "${MEASURE_QUIET_MAX:-10}" || LABEL="${MEASURE_LABEL:-not quiet: other work running}"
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
for run in 1 2 3; do
  { echo "label: $LABEL"; ambient; } > "$OUT/run$run.ambient.txt"
  "$BIN" > "$OUT/run$run.txt" 2>&1
  echo "run $run done" >&2
done
echo "$OUT"
