#!/usr/bin/env bash
# The room bench's heavier contents landing on the GPU (world_gpu's measure_a_heavy_room_landing,
# release) three times, then the pick's cost (spatial_pick_null's measure_picking, release, null
# host) three times, in one hold of the shared measuring lock taken as `world`, the kernel-log hang
# watcher armed around every GPU run, the ambient conditions recorded at the start and the end. The
# binaries come from a clean snapshot (crates/world/scripts/snapshot.sh), their trees beside them;
# only after the room passed on lavapipe with validation.
#
#   nix develop .#interface -c bash crates/world/scripts/measure-landing.sh <out dir>
set -u
out=${1:?usage: measure-landing.sh <out dir>}
root=$(pwd)
room=${ROOM_BIN:-$root/target/next-world/bins/world-gpu-room}
pick=${PICK_BIN:-$root/target/next-world/bins/pick-measure}
tools=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"
for b in "$room" "$pick"; do
  [ -x "$b" ] || { echo "no binary at $b"; exit 2; }
  [ -e "$b.tree" ] && cp "$b.tree" "$out/$(basename "$b").tree"
done
"$tools/take-lock.sh" world "the heavy room landing on the GPU (3 runs) and a pick's cost (3 runs)" || { echo "no lock taken: stopping"; exit 3; }
trap '"$tools/release-lock.sh" world' EXIT INT TERM
quiet=yes
bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-start.json"
hung=0
for i in 1 2 3; do
  [ "$hung" = 0 ] || break
  : > "$out/hang.txt"
  ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$room" ) & watcher=$!
  sleep 1
  timeout 300 "$room" --ignored --nocapture --test-threads 1 measure_a_heavy_room_landing > "$out/room-$i.txt" 2>&1
  echo "room $i: exit $? ($(date +%T))"
  pkill -P "$watcher" 2>/dev/null; kill "$watcher" 2>/dev/null
  if [ -s "$out/hang.txt" ]; then echo "GPU HANG during room $i: $(cat "$out/hang.txt")"; hung=1; fi
done
for i in 1 2 3; do
  "$pick" --ignored --nocapture --test-threads 1 measure_picking > "$out/pick-$i.txt" 2>&1
  echo "pick $i: exit $? ($(date +%T))"
done
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-end.json"
grep -h "heavy room\|late at\|on the Stage thread" "$out"/room-*.txt
grep -h "picks" "$out"/pick-*.txt
