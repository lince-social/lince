#!/usr/bin/env bash
set -euo pipefail

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
export TMPDIR="$scratch"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA WAYLAND_DISPLAY DISPLAY
mkdir -p target/desktop-smoke
binary=$(realpath "$1")
shift
for suite; do
  "$binary" drive --host null --suite "$suite" --limit 300 --revision "$GITHUB_SHA" \
    --report "$PWD/target/desktop-smoke/$suite.json"
done
