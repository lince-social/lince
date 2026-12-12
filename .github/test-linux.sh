#!/usr/bin/env bash
set -euo pipefail

# Keep Cargo and rustup available while tests run against empty application data.
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA
export RUST_MIN_STACK=33554432

if (( $# )); then
    "$1" drive --suite all --host headless
else
    cargo test --locked -p nucleus --lib transfer
    cargo test --locked -p lince-presentation-models -p lince-sync -p lince-spaces --lib
    cargo test --locked -p engine --test '*transfer*' --test transport_journey --test map_geometry
    cargo test --locked -p store --test 'transfer_*' --test transport
    cargo test --locked -p lince-map --features software --tests -- --test-threads=1
fi
