#!/usr/bin/env bash
# Measures the World's jobs (world-bench, `fast` profile) under the shared measuring lock
# (07-workstreams.md §4): waits while a foreign lock younger than 30 minutes exists, takes the lock
# as "workstream=world <time> <what>", waits for 30 s of quiet with the shared tool (keeping the
# lock however long that takes), runs the bench three times recording the ambient conditions
# before each run, and releases the lock. At most 12 minutes of measuring.
#
#   crates/world/scripts/measure.sh <out-dir> [world-bench arguments...]
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
LOCK="$REPO/target/.measuring.lock"
TOOLS="$REPO/.agents/reports/interface-architecture/tools"
BIN="$REPO/target/next-world/fast/world-bench"
OUT="$1"; shift
mkdir -p "$OUT"
LOG="$OUT/measure.log"
say() { echo "$(date -Is) $*" | tee -a "$LOG" >&2; }
[ -x "$BIN" ] || { say "build first: crates/world/scripts/cargo.sh build -p lince-world --bin world-bench --profile fast"; exit 2; }

age() { echo $(( $(date +%s) - $(stat -c %Y "$LOCK" 2>/dev/null || date +%s) )); }
# The owner of a lock is the first workstream name in its text (as the shared guard reads it).
owner() { grep -oiE 'stage|content|dynamics|backend|program|compositor|world|boards' "$LOCK" 2>/dev/null | head -n 1 | tr 'A-Z' 'a-z'; }
while [ -e "$LOCK" ] && [ "$(owner)" != "world" ] && [ "$(age)" -lt 1800 ]; do
  say "waiting: foreign lock $(head -c 120 "$LOCK" | tr '\n' ' ')"; sleep 10
done
( set -o noclobber; printf 'workstream=world %s world-bench: world list, splat cut and sort, imports\n' "$(date -Is)" > "$LOCK" ) 2>/dev/null || { say "could not take the lock"; exit 75; }
trap 'rm -f "$LOCK"; say "lock released"' EXIT
say "lock taken"
until "$TOOLS/wait-quiet.sh" world 20; do
  say "no quiet 30 s in 20 minutes; keeping the lock and waiting again (tell main)"
done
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
  say "run $run: $BIN --json $*"
  "$BIN" --json "$@" > "$OUT/run$run.json" 2> "$OUT/run$run.txt"
  tail -1 "$OUT/run$run.txt" | tee -a "$LOG" >&2
done
say "done in $(( $(date +%s) - START )) s"
