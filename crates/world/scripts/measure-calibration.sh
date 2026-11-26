#!/usr/bin/env bash
# One hold of the shared measuring lock (taken as `world`): the heavy room landing (world_gpu's
# measure_a_heavy_room_landing, release, LINCE_STAGE_WORLD_LOG=1) three times, then h2-fly twice
# with the governor's terms kept (LINCE_STAGE_GOVERNOR_LOG=1) and the frame records written, for
# fit-governor.py (the Stage's DW-21). The kernel-log hang watcher is armed around every GPU run;
# the ambient conditions are recorded at the start and the end. Binaries from a clean snapshot.
#
#   nix develop .#interface -c bash crates/world/scripts/measure-calibration.sh <out dir>
set -u
out=${1:?usage: measure-calibration.sh <out dir>}
root=$(pwd)
room=${ROOM_BIN:-$root/target/next-world/bins/world-gpu-room}
proof=${PROOF_BIN:-$root/target/next-world/bins/stage-proof-cal}
fly_s=${SECONDS_FLY:-40}
tools=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"
for b in "$room" "$proof"; do
  [ -x "$b" ] || { echo "no binary at $b"; exit 2; }
  [ -e "$b.tree" ] && cp "$b.tree" "$out/$(basename "$b").tree"
done
"$tools/take-lock.sh" world "the heavy room landing (3 runs) and h2-fly with the governor's terms (2 runs)" || { echo "no lock taken: stopping"; exit 3; }
trap '"$tools/release-lock.sh" world' EXIT INT TERM
quiet=yes
bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-start.json"
hung=0
watched() {  # watched <name> <command...>: the command with the hang watcher armed
  local name=$1; shift
  [ "$hung" = 0 ] || return 0
  : > "$out/hang-$name.txt"
  ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang-$name.txt"; pkill -f "$1" ) & local w=$!
  sleep 1
  "$@"
  echo "$name: exit $? ($(date +%T))"
  pkill -P "$w" 2>/dev/null; kill "$w" 2>/dev/null
  if [ -s "$out/hang-$name.txt" ]; then echo "GPU HANG during $name: $(cat "$out/hang-$name.txt")"; hung=1; fi
}
for i in 1 2 3; do
  LINCE_STAGE_WORLD_LOG=1 watched "room-$i" timeout 300 "$room" --ignored --nocapture --test-threads 1 measure_a_heavy_room_landing > "$out/room-$i.txt" 2>&1
done
for i in 1 2; do
  LINCE_STAGE_GOVERNOR_LOG=1 watched "cal-$i" timeout 300 "$proof" h2-fly --seconds "$fly_s" --records "$out/cal-$i-records.json" > "$out/cal-$i.json" 2> "$out/cal-$i.err"
done
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-end.json"
grep -h "heavy room\|late at\|heavy at\|on the Stage thread\|world-log" "$out"/room-*.txt | cut -c1-220
python3 "$root/crates/world/scripts/fit-governor.py" "$out"/cal-*-records.json
