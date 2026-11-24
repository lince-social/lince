#!/usr/bin/env bash
# Runs H1 configurations under the shared measuring lock (07-workstreams.md §4) and records the
# ambient conditions with every run.
#
#   measure.sh <out-dir> <label>=<binary> [args...] [-- <label>=<binary> [args...]] ...
#
# Protocol: wait while a foreign lock younger than 30 minutes exists; take the lock; wait until no
# cargo or rustc process has existed for 30 seconds; run each configuration three times; release the
# lock. Configurations run round-robin. A batch never exceeds 12 minutes: runs left over are
# reported as not run.
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
LOCK="$REPO/target/.measuring.lock"
OUT="$1"; shift
mkdir -p "$OUT"
LOG="$OUT/measure.log"
say() { echo "$(date -Is) $*" | tee -a "$LOG" >&2; }

lock_age() { echo $(( $(date +%s) - $(stat -c %Y "$LOCK" 2>/dev/null || date +%s) )); }
while [ -e "$LOCK" ] && ! grep -q "^workstream=dynamics" "$LOCK" 2>/dev/null && [ "$(lock_age)" -lt 1800 ]; do
  say "waiting: foreign lock $(head -c 120 "$LOCK" | tr '\n' ' ')"; sleep 10
done
( set -o noclobber; printf 'workstream=dynamics\ntask=H1 step time\ntime=%s\npid=%s\n' "$(date -Is)" "$$" > "$LOCK" ) 2>/dev/null || { say "could not take the lock"; exit 75; }
trap 'rm -f "$LOCK"; say "lock released"' EXIT
say "lock taken"
START=$(date +%s)

# Compiles that started before the lock may finish (§4); none may start while it is held.
WAIT_MAX="${MEASURE_WAIT_MAX:-300}"
quiet=0
while [ $quiet -lt 30 ]; do
  if pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; then quiet=0; else quiet=$((quiet + 2)); fi
  sleep 2
  if [ $(( $(date +%s) - START )) -gt "$WAIT_MAX" ]; then say "compiles did not stop within $WAIT_MAX s; measuring anyway, labelled"; break; fi
done
say "no cargo or rustc for ${quiet} s"
# The 12 minutes of measuring count from here.
START=$(date +%s)

ambient() {
  local f="$1"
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
  } > "$f"
}

# Configurations: label=binary followed by its arguments, separated by "--".
labels=(); bins=(); argss=()
while [ $# -gt 0 ]; do
  spec="$1"; shift
  args=""
  while [ $# -gt 0 ] && [ "$1" != "--" ]; do args="$args $1"; shift; done
  [ $# -gt 0 ] && shift
  labels+=("${spec%%=*}"); bins+=("${spec#*=}"); argss+=("$args")
done
# Round-robin, so that every configuration sees the same conditions (heat, load).
n=0
for run in 1 2 3; do
  for k in "${!labels[@]}"; do
    label="${labels[$k]}"; bin="${bins[$k]}"
    if [ $(( $(date +%s) - START )) -gt 660 ]; then say "12-minute limit: $label run $run not run"; continue; fi
    ambient "$OUT/$label.run$run.ambient.txt"
    say "$label run $run: $bin${argss[$k]}"
    # shellcheck disable=SC2086
    "$bin" --json ${argss[$k]} > "$OUT/$label.run$run.json" 2> "$OUT/$label.run$run.txt"
    tail -1 "$OUT/$label.run$run.txt" | tee -a "$LOG" >&2
    n=$((n + 1))
  done
done
say "$n runs in $(( $(date +%s) - START )) s"
