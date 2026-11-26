#!/usr/bin/env bash
# Runs the compositor's benchmarks under the measuring lock (07-workstreams.md §4), before and
# after binaries round-robin, three runs each, ambient conditions before and after.
#
# usage: measure-benches.sh <out-dir> <label>=<bench binary> ... [-- <test filter and options>]
# Run inside the development shell (the binaries need its libraries). Takes the lock, waits for
# quiet, measures directly (not through a guard), releases.
set -u
out=$1; shift
pairs=(); while [ $# -gt 0 ] && [ "$1" != "--" ]; do pairs+=("$1"); shift; done
[ $# -gt 0 ] && shift
filter=("$@")
root=/home/user/git/lince-social/lince
lock=$root/target/.measuring.lock
tools=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"
while [ -e "$lock" ] && ! grep -qi compositor "$lock"; do sleep 5; done
echo "workstream=compositor $(date -Iseconds) compositor benches: ${pairs[*]}" > "$lock"
trap 'rm -f "$lock"' EXIT
"$tools/wait-quiet.sh" compositor 10 || echo "not quiet within 10 min: measured anyway" >> "$out/notes.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-before.json" 2>/dev/null
for run in 1 2 3; do
  for p in "${pairs[@]}"; do
    label=${p%%=*}; bin=${p#*=}
    "$bin" "${filter[@]}" > "$out/$label-$run.txt" 2>&1
  done
done
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-after.json" 2>/dev/null
