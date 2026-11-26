#!/usr/bin/env bash
# A pick's cost in 3D (the Stage's DW-19): spatial_pick_null's measure_picking, release, three runs
# under the shared measuring lock taken as `world` with the shared helpers, the ambient conditions
# recorded at the start and the end. The null host: no GPU. BIN is the test binary, built from a
# clean snapshot (crates/world/scripts/snapshot.sh), its tree beside it.
#
#   nix develop .#interface -c bash crates/world/scripts/measure-pick.sh <out dir>
set -u
out=${1:?usage: measure-pick.sh <out dir>}
root=$(pwd)
bin=${BIN:-$root/target/next-world/bins/pick-measure}
tools=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"
[ -x "$bin" ] || { echo "no binary at $bin"; exit 2; }
[ -e "$bin.tree" ] && cp "$bin.tree" "$out/binary.tree"
"$tools/take-lock.sh" world "a pick's cost in 3D (measure_picking, release, 3 runs)" || { echo "no lock taken: stopping"; exit 3; }
trap '"$tools/release-lock.sh" world' EXIT INT TERM
quiet=yes
bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-start.json"
for i in 1 2 3; do
  "$bin" --ignored --nocapture --test-threads 1 measure_picking > "$out/run-$i.txt" 2>&1
  echo "run $i: exit $? ($(date +%T))"
done
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-end.json"
grep -h "picks" "$out"/run-*.txt
