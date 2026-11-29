#!/usr/bin/env bash
# One hold of the measuring lock for the 3D workstream's round-4 figures (07-workstreams.md §4):
#   1. the room bench (spatial_records_null measure_installing_a_room, release, null host): the
#      binary before DW-15 and after, interleaved, REPS each;
#   2. a hill behind a still camera (measure_tiles_at_rest): LINCE_STAGE_TILE_BOUNDS=loose (as before
#      W-71) and bounded, interleaved, REPS_REST each (33 s a run);
#   3. the Program's room on the GPU (lince-interface window --room, SECONDS each), REPS_ROOM runs, each
#      inside tools/hang-watch.sh, through crates/interface/scripts/window.sh (a window in Niri).
# Ambient conditions before each run. Binaries from target/next-world/bins (kept with their trees by
# snapshot.sh): records-room-before, records-room-after, lince-interface-room.
#
#   crates/world/scripts/measure-room.sh <out dir>       (from the repository root, outside the shell)
# The Room must be in the dev scene first: `nix develop .#interface -c target/next-world/bins/lince-interface-room fixtures`
# once (idempotent).
set -u
root=$(git rev-parse --show-toplevel)
out=${1:?usage: measure-room.sh <out dir>}
mkdir -p "$out"
tools=$root/.agents/reports/interface-architecture/tools
bins=$root/target/next-world/bins
REPS=${REPS:-3}
REPS_REST=${REPS_REST:-2}
REPS_ROOM=${REPS_ROOM:-3}
SECONDS_ROOM=${SECONDS_ROOM:-10}
ambient() { python3 "$root/crates/stage/scripts/ambient.py" > "$out/$1.ambient.json" 2>/dev/null; }
for b in records-room-before records-room-after lince-interface-room; do
  [ -x "$bins/$b" ] || { echo "missing $bins/$b"; exit 2; }
  cp "$bins/$b.tree" "$out/" 2>/dev/null
done
"$tools/take-lock.sh" world "round-4 figures: room bench before/after DW-15, tiles at rest, the room on the GPU" || exit 1
trap '"$tools/release-lock.sh" world' EXIT
"$tools/wait-quiet.sh" world
echo "measuring from $(date +%T)"
for r in $(seq 1 "$REPS"); do
  for v in before after; do
    ambient "bench-$v-$r"
    "$bins/records-room-$v" measure_installing_a_room --ignored --nocapture > "$out/bench-$v-$r.txt" 2>&1
    echo "bench $v $r: $(grep -E 'records frame' "$out/bench-$v-$r.txt" | head -1)"
  done
done
for r in $(seq 1 "$REPS_REST"); do
  for v in loose bounded; do
    ambient "rest-$v-$r"
    if [ "$v" = loose ]; then
      LINCE_STAGE_TILE_BOUNDS=loose "$bins/records-room-after" measure_tiles_at_rest --ignored --nocapture > "$out/rest-$v-$r.txt" 2>&1
    else
      "$bins/records-room-after" measure_tiles_at_rest --ignored --nocapture > "$out/rest-$v-$r.txt" 2>&1
    fi
    echo "rest $v $r: $(grep -E 'at rest' "$out/rest-$v-$r.txt" | head -1)"
  done
done
for r in $(seq 1 "$REPS_ROOM"); do
  ambient "room-$r"
  # Inside the development shell (lince-interface needs its libraries); window.sh arms the watcher too.
  "$tools/hang-watch.sh" nix develop "$root#interface" -c bash "$root/crates/interface/scripts/window.sh" "$bins/lince-interface-room" "$out/room-$r.json" -- --room --seconds "$SECONDS_ROOM" > "$out/room-$r.log" 2>&1
  code=$?
  echo "room $r: exit $code"
  [ "$code" = 99 ] && { echo "GPU HANG: stopping"; break; }
done
echo "done at $(date +%T)"
