#!/usr/bin/env bash
set -euo pipefail

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
export CARGO_PROFILE_RELEASE_LTO=thin
export RUST_MIN_STACK=33554432
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA
export LINCE_CONTENT="$PWD/institute/trails"
logs="$PWD/target/workspace-desktop"
mkdir -p "$HOME" "$logs"
mkdir -m 700 "$XDG_RUNTIME_DIR"
run_workspace_test() {
  local name=$1
  local executable=$2
  local log="$logs/$name.log"
  /usr/bin/time -f "peak_kib=%M elapsed=%e" "$executable" --ignored --nocapture --test-threads=1 "$name" 2>&1 | tee "$log" || return 1
  grep -q 'test result: ok. 1 passed' "$log"
}

cargo test --release --locked -p nucleus -p lince-interface --features lince-interface/measure --lib --test workspace_parts --no-run --message-format=json-render-diagnostics |
  jq -c 'select(.reason == "compiler-artifact" and .executable != null)' > "$scratch/tests"
binary() {
  jq -er --arg name "$1" 'select(.target.name == $name) | .executable' "$scratch/tests"
}
fail=0
run_workspace_test workspace_file_timings "$(binary workspace_parts)" || fail=1
desktop=$(binary lince_interface)
run_workspace_test accepted_native_gesture_timing "$desktop" || fail=1
run_workspace_test workspace_background_routes_with_live_subscriptions "$desktop" || fail=1
exit "$fail"
