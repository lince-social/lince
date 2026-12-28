#!/usr/bin/env bash
set -euo pipefail
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA
if [[ ",$FEATURES," == *"/instinct,"* ]]; then
  export LINCE_CONTENT="${LINCE_CONTENT-$PWD/institute/trails}"
fi

read -ra selected <<< "$PACKAGES"
args=(--locked)
for package in "${selected[@]}"; do
  args+=(-p "$package")
  if [[ $package == lince-interface ]]; then
    export LINCE_GEIST_TEST_WORKER="${CARGO_TARGET_DIR:-$PWD/target}/debug/lince-interface"
  fi
done
if [[ -n $FEATURES ]]; then args+=(--features "$FEATURES"); fi
run_tests() {
  if [[ " $PACKAGES " == *" lince-stage "* ]]; then
    cargo "$@" --message-format=json-render-diagnostics 2>&1 | tee "$log" | sed -u '/^{"reason":/d'
  else
    cargo "$@" 2>&1 | tee "$log"
  fi
}
failures=0
count=$(jq -e 'length | select(. > 0)' <<< "$COMMANDS")
for ((i=0; i<count; i++)); do
  mapfile -t command < <(jq -r ".[$i][]" <<< "$COMMANDS")
  if [[ ${command[0]} == test ]]; then command+=(--no-fail-fast); fi
  echo "::group::cargo ${command[*]} ${args[*]}"
  log=$scratch/test-$i.log
  if ! run_tests "${command[@]}" "${args[@]}"; then
    failed=$(sed -E 's/\x1b\[[0-9;]*[A-Za-z]//g' "$log" | awk '
      /^error: [0-9]+ targets? failed:/ { listing = 1; next }
      listing && /^[[:space:]]+`/ { sub(/^[[:space:]]+`/, ""); sub(/`[[:space:]]*$/, ""); print; next }
      { listing = 0 }
    ' | paste -sd ',' -)
    echo "::error::cargo ${command[0]} failed for $PACKAGES in group $((i+1)) $failed"
    failures=$((failures+1))
  fi
  echo "::endgroup::"
done
((failures == 0))
if [[ " $PACKAGES " == *" lince-stage "* || " $PACKAGES " == *" lince-interface "* ]]; then
  bash .github/scripts/stage-3d.sh "$scratch"
fi
