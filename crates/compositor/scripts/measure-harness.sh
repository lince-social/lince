#!/usr/bin/env bash
# The programs' harness under the measuring lock (07-workstreams.md §4): takes the lock, waits for
# quiet, records the ambient conditions, runs programs-harness.py directly at normal priority with
# the test programs from nix (vulkan-tools, mpv), and releases the lock.
#
# usage: measure-harness.sh <out-dir> <lince-interface> [harness options...]
# Run from the repository root inside the development shell (nix develop .#interface).
set -u
out=$1; interface=$2; shift 2
root=/home/user/git/lince-social/lince
tools=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"
# The shared helpers: taken once free for 2 minutes since the last release; held at most 20 min
# (split longer harnesses into holds with --runs and --clients).
"$tools/take-lock.sh" compositor "programs' harness: $*"
trap '"$tools/release-lock.sh" compositor' EXIT
"$tools/wait-quiet.sh" compositor 10 || echo "not quiet within 10 min: measured anyway" >> "$out/notes.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-before.json" 2>/dev/null
nix shell nixpkgs#vulkan-tools nixpkgs#mpv -c python3 "$root/crates/compositor/scripts/programs-harness.py" \
  --interface "$interface" --probe "$root/target/next-compositor/fast/pacing-probe" --out "$out" "$@" > "$out/harness.log" 2>&1
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-after.json" 2>/dev/null
