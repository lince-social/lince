#!/usr/bin/env bash
# F5's measurements for the 3D workstream (DW-28) in one hold of the shared measuring lock taken as
# `world` (07-workstreams.md §4): the calibration of an effect slice's parts at the GPU's lowest
# clock (the in-crate measure_cost_at_the_lowest_clock, CAL runs of the release lib test binary
# LIB) and then, with PROOF variants, the proof's effect scenarios through measure-h2.sh in the same
# hold (h2-fly with LINCE_PROOF_EFFECTS, flat-splats with LINCE_PROOF_SCENE=effects). The kernel-log
# hang watcher is armed around every run; the ambient conditions are recorded at the start and the
# end; the binaries come from clean snapshots (snapshot.sh), their trees copied beside the results.
#
#   nix develop .#interface -c bash crates/world/scripts/measure-effects.sh <out dir> [variant...]
#
# LIB (target/next-world/bins/stage-lib-dw28), CAL (3; 0 leaves the calibration out), BIN (the
# stage-proof binary for the variants), and measure-h2.sh's own switches (REPS, B2B, SECONDS_*).
set -u
out=${1:?usage: measure-effects.sh <out dir> [variant...]}; shift
root=$(pwd)
tools=$root/.agents/reports/interface-architecture/tools
lib=${LIB:-$root/target/next-world/bins/stage-lib-dw28}
cal=${CAL:-3}
mkdir -p "$out"
"$tools/take-lock.sh" world "F5: an effect slice's parts at the lowest clock ($cal) and effects in the proof: $*" || { echo "no lock taken: stopping"; exit 3; }
trap '"$tools/release-lock.sh" world' EXIT INT TERM
held_at=$(date +%s)
quiet=yes
bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet" > "$out/busy.txt"
pgrep -a rustc | cut -c1-160 >> "$out/busy.txt"
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-start.json"
export LINCE_STAGE_CACHE_DIR=${LINCE_STAGE_CACHE_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache}
if [ "$cal" -gt 0 ]; then
  [ -x "$lib" ] || { echo "no binary at $lib"; exit 2; }
  [ -e "$lib.tree" ] && cp "$lib.tree" "$out/$(basename "$lib").tree"
  for i in $(seq 1 "$cal"); do
    "$tools/hang-watch.sh" "$lib" --ignored --exact gpu::world::effect::tests::measure_cost_at_the_lowest_clock --nocapture --test-threads 1 > "$out/cal-$i.txt" 2>&1
    code=$?
    echo "cal $i: exit $code ($(date +%T))"
    [ "$code" = 99 ] && { echo "GPU HANG during cal $i: stopping"; exit 99; }
  done
fi
if [ $# -gt 0 ]; then
  HELD=1 bash "$root/crates/world/scripts/measure-h2.sh" "$out" "$@"
fi
python3 "$root/crates/stage/scripts/ambient.py" > "$out/ambient-end.json"
echo "done in $(( $(date +%s) - held_at )) s"
