#!/usr/bin/env bash
# The whole calibration in one command: nine batches, each under the measurement lock (quiet.sh), each at most
# 12 minutes, with at least 3 minutes between two of them.
#
#   measure-all.sh <output directory> [batch names...]
#
# Inside a batch every measurement is repeated three times; the summary reports the median and the spread
# ((max - min) / median). A batch with a figure whose spread exceeds 15 % is repeated once
# (batch-<name>-rerun.json); the summary then uses, per figure, the run with the smaller spread and marks a
# figure that is disturbed in both runs.
#
# Batch files and the merged raw results go into the output directory. A batch whose file exists is skipped,
# so the script can be re-run after an interruption. With batch names, only those batches run.
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
OUT="${1:?output directory}"
shift
ONLY=("$@")
mkdir -p "$OUT"
S="$REPO/crates/calibration/scripts"
BINS="$REPO/target/calibration/bins"
COMMON=(--repeats 3 --reps 30 --warm-ms 100)

wanted() { [ ${#ONLY[@]} -eq 0 ] || printf '%s\n' "${ONLY[@]}" | grep -qx "$1"; }

run_one() { # run_one <label> <file> <calibration arguments...>
  local label="$1" file="$2"; shift 2
  if [ -s "$file" ]; then echo "measure-all: $file exists, skipping"; return 0; fi
  "$S/quiet.sh" measure "$label" -- "$S/run.sh" run "$@" --out "$file.tmp" 2>&1 | grep --line-buffered -v '^warning: Git tree' | tee "${file%.json}.log"
  mv "$file.tmp" "$file"
}

batch() { # batch <name> <calibration arguments...>
  local name="$1"; shift
  wanted "$name" || return 0
  run_one "$name" "$OUT/batch-$name.json" "$@"
  if ! python3 "$S/summarize.py" --disturbed "$OUT/batch-$name.json" > "$OUT/batch-$name.disturbed.txt"; then
    echo "measure-all: batch $name has disturbed figures ($(wc -l < "$OUT/batch-$name.disturbed.txt") lines); repeating it once"
    run_one "$name-rerun" "$OUT/batch-$name-rerun.json" "$@"
    python3 "$S/summarize.py" --disturbed "$OUT/batch-$name-rerun.json" > "$OUT/batch-$name-rerun.disturbed.txt" || true
  fi
}

GPU_SKIP="cpu/,physics"
# 1-3. GPU tests alone, then with one and with four CPU-heavy threads (power sharing).
batch gpu-load0 "${COMMON[@]}" --skip "$GPU_SKIP" --load 0
batch gpu-load1 "${COMMON[@]}" --skip "$GPU_SKIP,platform,mod_,fill_4k/" --load 1 --settle-secs 30
batch gpu-load4 "${COMMON[@]}" --skip "$GPU_SKIP,platform,mod_,fill_4k/" --load 4 --settle-secs 45
# 4. One CPU thread that also walks 16 MiB: competition for the last-level cache the GPU shares.
batch gpu-load1-mem16 "${COMMON[@]}" --only fill/,text/,world/fill/4_lights_1_tap,blur/separable_full_res,vertex/rect_inner_root_style --skip mod_,srgb --load 1 --load-mem-mib 16 --settle-secs 20
# 5. Text on the CPU.
batch cpu-text "${COMMON[@]}" --only cpu/
# 6-9. Rigid bodies, one batch per compile-time configuration (each scenario has three measured windows).
#      The default and wide builds run every scenario; the determinism and baseline builds the planar ones.
for v in default wide; do
  batch "physics-$v" --only "physics/calibration-physics-$v" --physics-bins "$BINS"
done
for v in determinism baseline; do
  batch "physics-$v" --only "physics/calibration-physics-$v" --physics-bins "$BINS" --physics-only "/planar/"
done

"$S/run.sh" merge "$OUT/calibration-raw.json" "$OUT"/batch-*.json 2>&1 | grep -v '^warning: Git tree'
