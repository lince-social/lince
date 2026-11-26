#!/usr/bin/env bash
# A test binary on the real GPU with the kernel-log hang watcher armed (the 24 November hang: every
# real-GPU run, tests included, has it). Only after the same binary passed on lavapipe with
# validation (crates/stage/scripts/lavapipe.sh test). Run it through the shared guard, inside the
# development shell:
#
#   nix develop .#interface -c .agents/reports/interface-architecture/tools/run-guarded.sh world \
#     bash crates/world/scripts/gpu-test.sh <test binary> [test name filter]
#
# The watcher kills the binary at the first "GPU hang" in the kernel log and reports it.
set -u
bin=${1:?usage: gpu-test.sh <test binary> [test name filter]}
filter=${2:-}
log=$(mktemp /tmp/lince-gpu-test.XXXXXX)
hang=$(mktemp /tmp/lince-gpu-hang.XXXXXX)
( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$hang"; pkill -f "$bin" ) &
watcher=$!
sleep 1
timeout 1500 "$bin" ${filter:+"$filter"} --test-threads 1 --nocapture > "$log" 2>&1
code=$?
pkill -P "$watcher" 2>/dev/null
kill "$watcher" 2>/dev/null
[ -s "$hang" ] && echo "GPU HANG: $(cat "$hang")"
echo "$(basename "$bin") exit $code (real GPU, hang watcher armed)"
grep -E "^test .*\.\.\. (ok|FAILED)|test result|panicked|skipped" "$log" | head -20
echo "log: $log"
