#!/usr/bin/env bash
set -euo pipefail

out="$PWD/target/cad"
if [[ $ADAPTER == brepkit ]]; then
  cargo build --locked --release -p lince-laboratory --features cad-comparison --example lince-cad-brepkit --target-dir "$out"
  install -m755 "$out/release/examples/lince-cad-brepkit" "$out/release/"
  lock=Cargo.lock
else
  manifest="crates/laboratory/cad-workers/$ADAPTER/Cargo.toml"
  cargo build --locked --release --manifest-path "$manifest" --target-dir "$out"
  lock=$(dirname "$manifest")/Cargo.lock
fi
cp "$lock" "$out/release/"
