#!/usr/bin/env bash
# Lock-file protocol for the calibration measurements (the revised rule: the machine is in use by its owner,
# so measurements run under ambient desktop load and say so).
#
# Lock file: target/.measuring.lock, shared with the other agent working in this checkout.
#   1. Announce first: take the lock as soon as there is no fresh foreign lock. From then on the other agent
#      starts no cargo, rustc or measurement.
#   2. Then wait until no cargo or rustc process has existed for 30 seconds and the package is at or below
#      65 C. The load average is not a gate; it is recorded with the results.
#   3. Run one batch (12 minutes at most), release the lock at once, and leave at least 3 minutes before taking
#      it again, so the other agent gets its turns.
#   A lock older than 30 minutes is stale and may be deleted. While a fresh foreign lock exists we neither
#   build nor run anything heavy.
#
# Usage:
#   quiet.sh status                      lock state, cargo/rustc processes, load average, package temperature
#   quiet.sh check                       exit 0 if we may build/run now, 75 if a fresh foreign lock exists
#   quiet.sh wait-lock                   block until no fresh foreign lock exists (run in the background)
#   quiet.sh measure <label> -- cmd...   the protocol above around one batch
#   quiet.sh release                     delete the lock if it is ours

set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
LOCK="$REPO/target/.measuring.lock"
LAST_RELEASE="$REPO/target/calibration/.last-release"
TASK="p0-calibration"
STALE_SECS=$((30 * 60))
GAP_SECS="${QUIET_GAP_SECS:-180}"            # between two of our batches
BATCH_MAX_SECS="${QUIET_BATCH_MAX_SECS:-720}" # one batch
SETTLE_MAX_SECS="${QUIET_SETTLE_MAX_SECS:-600}" # give the lock back if the machine does not settle in this time
NO_BUILD_SECS=30
MAX_TEMP_C="${QUIET_MAX_TEMP_C:-65}"

lock_age() { echo $(( $(date +%s) - $(stat -c %Y "$LOCK" 2>/dev/null || date +%s) )); }
lock_is_ours() { [ -f "$LOCK" ] && grep -q "^task=$TASK\b" "$LOCK" 2>/dev/null; }

# 0 = a fresh lock of another task exists
foreign_lock() {
  [ -e "$LOCK" ] || return 1
  lock_is_ours && return 1
  if [ "$(lock_age)" -ge "$STALE_SECS" ]; then
    echo "quiet.sh: removing stale lock ($(lock_age) s old): $(head -c 200 "$LOCK" | tr '\n' ' ')" >&2
    rm -f "$LOCK"
    return 1
  fi
  return 0
}

building() { pgrep -x cargo >/dev/null 2>&1 || pgrep -x rustc >/dev/null 2>&1; }
pkg_temp() {
  for z in /sys/class/thermal/thermal_zone*; do
    if [ "$(cat "$z/type" 2>/dev/null)" = "x86_pkg_temp" ]; then echo $(( $(cat "$z/temp") / 1000 )); return; fi
  done
  echo 0
}

status() {
  if [ -e "$LOCK" ]; then
    echo "lock: present, age $(lock_age) s, ours=$(lock_is_ours && echo yes || echo no): $(head -c 200 "$LOCK" | tr '\n' ' ')"
  else
    echo "lock: absent"
  fi
  echo "cargo processes: $(pgrep -x cargo | wc -l), rustc processes: $(pgrep -x rustc | wc -l)"
  echo "loadavg: $(cat /proc/loadavg)"
  echo "package temperature: $(pkg_temp) C (gate $MAX_TEMP_C C)"
}

wait_lock() { until ! foreign_lock; do sleep 5; done; }

# Take the lock atomically; fails if someone else created it in the meantime.
acquire() {
  mkdir -p "$(dirname "$LOCK")"
  ( set -o noclobber; printf 'task=%s\nlabel=%s\ntime=%s\nepoch=%s\npid=%s\n' "$TASK" "$1" "$(date -Is)" "$(date +%s)" "$$" > "$LOCK" ) 2>/dev/null
}

release() {
  if lock_is_ours; then
    rm -f "$LOCK"
    mkdir -p "$(dirname "$LAST_RELEASE")"
    date +%s > "$LAST_RELEASE"
  fi
}

# With the lock held: no cargo/rustc for NO_BUILD_SECS and the package cooled. 1 = did not settle in time.
wait_settled() {
  local start quiet_since now
  start=$(date +%s)
  quiet_since=$start
  while :; do
    now=$(date +%s)
    if building; then quiet_since=$now; fi
    if [ $((now - quiet_since)) -ge "$NO_BUILD_SECS" ] && [ "$(pkg_temp)" -le "$MAX_TEMP_C" ]; then return 0; fi
    if [ $((now - start)) -ge "$SETTLE_MAX_SECS" ]; then return 1; fi
    sleep 3
  done
}

case "${1:-status}" in
  status) status ;;
  check) if foreign_lock; then status; exit 75; fi ;;
  wait-lock) wait_lock; status ;;
  release) release; status ;;
  measure)
    label="${2:?label}"; shift 2
    [ "${1:-}" = "--" ] && shift
    while :; do
      # Our own gap since the last batch.
      while [ -f "$LAST_RELEASE" ] && [ $(( $(date +%s) - $(cat "$LAST_RELEASE") )) -lt "$GAP_SECS" ]; do sleep 5; done
      wait_lock
      acquire "$label" || { sleep 2; continue; }
      trap release EXIT INT TERM
      echo "quiet.sh: lock taken for '$label' at $(date -Is); loadavg $(cat /proc/loadavg); package $(pkg_temp) C"
      if wait_settled; then break; fi
      echo "quiet.sh: not settled within $SETTLE_MAX_SECS s (cargo/rustc still running or package above $MAX_TEMP_C C); giving the lock back and retrying"
      release
      trap - EXIT INT TERM
    done
    echo "quiet.sh: settled at $(date -Is): no cargo/rustc for $NO_BUILD_SECS s, package $(pkg_temp) C, loadavg $(cat /proc/loadavg); starting the batch"
    timeout --signal=TERM "$BATCH_MAX_SECS" "$@"
    rc=$?
    release
    trap - EXIT INT TERM
    echo "quiet.sh: lock released for '$label' at $(date -Is); exit $rc; loadavg $(cat /proc/loadavg); package $(pkg_temp) C"
    exit $rc
    ;;
  *) echo "usage: quiet.sh status|check|wait-lock|measure <label> -- cmd...|release" >&2; exit 2 ;;
esac
