#!/usr/bin/env bash
set -euo pipefail

head=$PWD
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
git fetch --depth=1 origin main
git archive FETCH_HEAD | tar -x -C "$scratch"
printf 'Main %s\nBranch %s\n' "$(git rev-parse FETCH_HEAD)" "$(git rev-parse HEAD)"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
mkdir -p "$HOME"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA
export CARGO_PROFILE_RELEASE_LTO=thin
for component in stage nucleus; do
  cp "crates/$component/tests/workspace_timing.rs" "$scratch/crates/$component/tests/workspace_timing.rs"
done

for variant in main branch; do
  if [[ $variant == main ]]; then cd "$scratch"; else cd "$head"; fi
  export CARGO_TARGET_DIR="$head/target/workspace-$variant"
  mkdir -p "$CARGO_TARGET_DIR"
  cargo test --release --locked -p lince-stage -p nucleus --features lince-stage/measure --test workspace_timing --no-run --message-format=json-render-diagnostics |
    jq -r 'select(.reason == "compiler-artifact" and .target.name == "workspace_timing" and .executable != null) | .executable' > "$CARGO_TARGET_DIR/binaries"
  test "$(wc -l < "$CARGO_TARGET_DIR/binaries")" -eq 2
done
cd "$head"
for round in {1..5}; do
  variants=(main branch)
  if ((round % 2 == 0)); then variants=(branch main); fi
  for variant in "${variants[@]}"; do
    while IFS= read -r executable; do
      "$executable" --ignored --nocapture --test-threads=1 | tee -a "target/workspace-$variant/round-$round.log"
    done < "target/workspace-$variant/binaries"
  done
done
python3 -IB .github/scripts/workspace-timing.py
