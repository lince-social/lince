#!/usr/bin/env bash
# Measures the elements (the shared controls and the workspace tools) under the shared measuring
# lock (07-workstreams.md §4), recording the ambient conditions with every run.
#
#   measure.sh <out-dir> [binary, default: target/next-elements/fast/examples/measure]
#
# Build first, inside the dev shell, through the guard:
#   cargo-guarded.sh elements build -p lince-tools-workspace --profile fast --example measure
#
# Protocol: wait while another workstream's lock younger than 30 minutes exists; take the lock
# (one line: workstream=elements <time> <what>); wait for quiet with the shared wait-quiet.sh (at
# most 10 minutes; past that, measure anyway and label the runs with what was running); run the
# example three times, each with its ambient conditions; at most 12 minutes; release the lock.
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TOOLS="$REPO/.agents/reports/interface-architecture/tools"
LOCK="$REPO/target/.measuring.lock"
OUT="${1:?usage: measure.sh <out-dir> [binary]}"
BIN="${2:-$REPO/target/next-elements/fast/examples/measure}"
mkdir -p "$OUT"
LOG="$OUT/measure.log"
say() { echo "$(date -Is) $*" | tee -a "$LOG" >&2; }

owner() { grep -oiE 'shell|render|stage|content|dynamics|backend|program|compositor|world|boards|elements|seat|transport|next' "$LOCK" 2>/dev/null | head -n 1 | tr 'A-Z' 'a-z'; }
lock_age() { echo $(( $(date +%s) - $(stat -c %Y "$LOCK" 2>/dev/null || date +%s) )); }
while [ -e "$LOCK" ] && [ "$(owner)" != elements ] && [ "$(lock_age)" -lt 1800 ]; do
  say "waiting: another workstream's lock: $(head -c 120 "$LOCK" | tr '\n' ' ')"; sleep 10
done
( set -o noclobber; printf 'workstream=elements %s Content time per event of the controls and workspace tools (pid %s)\n' "$(date -Is)" "$$" > "$LOCK" ) 2>/dev/null || { say "could not take the lock"; exit 75; }
trap 'rm -f "$LOCK"; say "lock released"' EXIT
say "lock taken"
git -C "$REPO" rev-parse HEAD > "$OUT/commit.txt"
git -C "$REPO" status --short crates/controls crates/tools-workspace >> "$OUT/commit.txt"

LABEL=quiet
if "$TOOLS/wait-quiet.sh" elements 10; then
  say "quiet"
else
  LABEL="under load: $(ps -eo args= | grep -E '^(/[^ ]*/)?rustc |/target/next-' | grep -v next-elements | awk '{print $1}' | sort | uniq -c | tr '\n' ';')"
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
  if [ $(( $(date +%s) - START )) -gt 660 ]; then say "12-minute limit: run $run not run"; continue; fi
  ambient "$OUT/run$run.ambient.txt"
  say "run $run: $BIN"
  "$BIN" > "$OUT/run$run.txt" 2>&1
  say "run $run: exit $?"
done
say "done in $(( $(date +%s) - START )) s"
