#!/usr/bin/env bash
# H1 before and after the Media workstream's Stage commit (main's condition for the hooks in the
# Stage's frame path: with no stream attached a frame pays branches only). Two `stage-proof`
# binaries built from clean snapshots (target/next-media/bins/stage-proof-{before,after}, each
# with its .tree file); `h1-synthetic --seconds 10 --one-output` paced at 60 Hz and back to back,
# three runs each, interleaved, under the measuring lock and the kernel-log hang watcher, in a
# scope builds cannot starve (as render's measure.sh). Summarise with
# `python3 crates/stage/scripts/summarize.py <out dir>`.
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TOOLS="$REPO/.agents/reports/interface-architecture/tools"
BINS="$REPO/target/next-media/bins"
OUT="$REPO/target/next-media/measure/$(date +%Y%m%d-%H%M%S)-h1"
for b in before after; do [ -x "$BINS/stage-proof-$b" ] || { echo "no $BINS/stage-proof-$b" >&2; exit 2; }; done
mkdir -p "$OUT"
cp "$BINS"/stage-proof-before.tree "$BINS"/stage-proof-after.tree "$OUT"/
export LINCE_STAGE_CACHE_DIR="${LINCE_STAGE_CACHE_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache}"
"$TOOLS/take-lock.sh" media "measure: H1 before and after the media hooks (stage-proof, the GPU, headless)" || exit 75
trap '"$TOOLS/release-lock.sh" media' EXIT
LABEL="quiet"
"$TOOLS/wait-quiet.sh" media "${MEASURE_QUIET_MAX:-10}" || LABEL="not quiet: other work running"
echo "conditions: $LABEL" > "$OUT/label.txt"
scope=()
if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --scope --quiet --collect true 2>/dev/null; then
  scope=(systemd-run --user --scope --quiet --collect -p CPUWeight=1000 -p MemorySwapMax=0 -p MemoryLow=1G)
fi
cd "$REPO"
python3 crates/stage/scripts/ambient.py > "$OUT/ambient-start.json" 2>/dev/null || true
run() {  # run <name> <binary> <options...>
  local name=$1 bin=$2; shift 2
  nix develop .#interface -c "$TOOLS/hang-watch.sh" "${scope[@]}" "$bin" "$@" > "$OUT/$name.json" 2> "$OUT/$name.err"
  echo "$name: exit $? ($(date +%T))" | tee -a "$OUT/runs.txt" >&2
}
for rep in 1 2 3; do
  run "before-60-$rep" "$BINS/stage-proof-before" h1-synthetic --seconds 10 --one-output
  run "after-60-$rep" "$BINS/stage-proof-after" h1-synthetic --seconds 10 --one-output
  run "before-unpaced-$rep" "$BINS/stage-proof-before" h1-synthetic --seconds 10 --one-output --unpaced
  run "after-unpaced-$rep" "$BINS/stage-proof-after" h1-synthetic --seconds 10 --one-output --unpaced
done
python3 crates/stage/scripts/ambient.py > "$OUT/ambient-end.json" 2>/dev/null || true
echo "$OUT"
