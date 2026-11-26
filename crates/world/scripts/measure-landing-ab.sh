#!/usr/bin/env bash
# A model's landing before and after a change (W-74), in one hold of the shared measuring lock taken
# as `world` (07-workstreams.md §4): the heavy room landing on the GPU (world_gpu's
# measure_a_heavy_room_landing, release) with binaries A and B interleaved, REPS each, the kernel-log
# hang watcher armed around every GPU run; then the room bench on the null host (spatial_records_null's
# measure_installing_a_room, release) A and B interleaved, REPS each. The ambient conditions at the
# start and the end. Binaries from clean snapshots (snapshot.sh), their trees copied beside the
# results; only after the room passed on lavapipe with validation.
#
#   ROOM_A=… ROOM_B=… BENCH_A=… BENCH_B=… nix develop .#interface -c bash crates/world/scripts/measure-landing-ab.sh <out dir>
# ROOM_ENV_A / ROOM_ENV_B: an environment for the room runs of A or B (one binary, a rule switched
# off for "before").
set -u
out=${1:?usage: measure-landing-ab.sh <out dir>}
root=$(pwd)
tools=$root/.agents/reports/interface-architecture/tools
reps=${REPS:-3}
mkdir -p "$out"
for b in "${ROOM_A:?}" "${ROOM_B:?}" "${BENCH_A:?}" "${BENCH_B:?}"; do
  [ -x "$b" ] || { echo "no binary at $b"; exit 2; }
  [ -e "$b.tree" ] && cp "$b.tree" "$out/$(basename "$b").tree"
done
# HELD=1: the caller holds the lock (and waited for quiet) already.
if [ "${HELD:-0}" != 1 ]; then
  "$tools/take-lock.sh" world "a model's landing before and after (heavy room on the GPU, room bench): $(basename "$ROOM_A") / $(basename "$ROOM_B")" || { echo "no lock taken: stopping"; exit 3; }
  trap '"$tools/release-lock.sh" world' EXIT INT TERM
fi
held_at=$(date +%s)
quiet=yes
[ "${HELD:-0}" = 1 ] || bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-start.json"
hung=0
for i in $(seq 1 "$reps"); do
  for v in A B; do
    [ "$hung" = 0 ] || break
    if [ $(( $(date +%s) - held_at )) -ge 1080 ]; then echo "room $v $i: skipped, the hold's 20 minutes are nearly up"; continue; fi
    bin=$ROOM_A; envs=${ROOM_ENV_A:-}; [ "$v" = B ] && { bin=$ROOM_B; envs=${ROOM_ENV_B:-}; }
    : > "$out/hang.txt"
    ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$out/hang.txt"; pkill -f "$bin" ) & watcher=$!
    sleep 1
    # shellcheck disable=SC2086
    env $envs timeout 300 "$bin" --ignored --nocapture --test-threads 1 measure_a_heavy_room_landing > "$out/room-$v-$i.txt" 2>&1
    echo "room $v $i: exit $? ($(date +%T))"
    pkill -P "$watcher" 2>/dev/null; kill "$watcher" 2>/dev/null
    if [ -s "$out/hang.txt" ]; then echo "GPU HANG during room $v $i: $(cat "$out/hang.txt")"; hung=1; fi
  done
done
for i in $(seq 1 "$reps"); do
  for v in A B; do
    bin=$BENCH_A; [ "$v" = B ] && bin=$BENCH_B
    "$bin" --ignored --nocapture --test-threads 1 measure_installing_a_room > "$out/bench-$v-$i.txt" 2>&1
    echo "bench $v $i: exit $? ($(date +%T))"
  done
done
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-end.json"
for v in A B; do
  echo "== $v"
  grep -h "heavy room\|late at\|heavy at\|on the Stage thread" "$out"/room-$v-*.txt
  grep -h "longest: colliders" "$out"/bench-$v-*.txt
done
echo "done in $(( $(date +%s) - held_at )) s"
