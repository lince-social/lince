#!/usr/bin/env bash
# Round 6's second hold for the 3D workstream (07-workstreams.md §4), one hold of the shared lock:
#   1. a model's landing before and after W-74 (measure-landing-ab.sh: the heavy room on the GPU
#      and the null room bench, the binaries before and after interleaved);
#   2. H2 with DW-22's clock in the choice only (A) and also in the next frame's lead (B), the two
#      builds interleaved (measure-h2.sh with a binary per variant).
# Binaries from clean snapshots (snapshot.sh), their trees beside them, under target/next-world/bins.
#
#   nix develop .#interface -c bash crates/world/scripts/measure-round6.sh <out dir>
set -u
out=${1:?usage: measure-round6.sh <out dir>}
root=$(pwd)
tools=$root/.agents/reports/interface-architecture/tools
bins=$root/target/next-world/bins
mkdir -p "$out"
"$tools/take-lock.sh" world "round 6: a model's landing before and after W-74; H2 with the clock's lead (DW-22)" || { echo "no lock taken: stopping"; exit 3; }
trap '"$tools/release-lock.sh" world' EXIT INT TERM
quiet=yes
bash "$tools/wait-quiet.sh" world 5 || { quiet=no; echo "no quiet 30 s in 5 minutes: measuring anyway, labelled"; }
echo "quiet: $quiet ($(date +%T))"
HELD=1 REPS=${REPS_LANDING:-3} ROOM_A=$bins/world-gpu-room-pre74 ROOM_B=$bins/world-gpu-room-w74 BENCH_A=$bins/records-room-pre74 BENCH_B=$bins/records-room-w74 \
  bash "$root/crates/world/scripts/measure-landing-ab.sh" "$out/landing"
HELD=1 CLIENTS=1 REPS=${REPS_H2:-3} B2B=0 SECONDS_PACED=${SECONDS_PACED:-40} BIN=$bins/stage-proof-dw24 \
  bash "$root/crates/world/scripts/measure-h2.sh" "$out/lead" "choice:BIN=$bins/stage-proof-dw22c" "lead:"
echo "round 6 hold done at $(date +%T)"
