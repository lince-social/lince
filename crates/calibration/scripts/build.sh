#!/usr/bin/env bash
# Build the calibration binaries inside the project's development shell, from the repository root, into
# target/calibration (inside the repository's target/, separate from the main build).
#
#   build.sh                 the default build: `calibration` and the default-configuration physics binary
#   build.sh physics         also the physics binary in its other compile-time configurations
#   build.sh fast            development build without LTO into bins/dev/ (never for reported numbers)
#
# Honours the measurement lock: refuses to start while another task holds target/.measuring.lock.
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO"
"$REPO/crates/calibration/scripts/quiet.sh" check || { echo "build.sh: a measurement lock is held by another task; wait with 'quiet.sh wait-lock' and retry" >&2; exit 75; }
TARGET="$REPO/target/calibration"
BINS="$TARGET/bins"
build() { # build <extra cargo args...>
  nix develop .#interface -c env CARGO_TARGET_DIR="$TARGET" cargo build --release --manifest-path crates/calibration/Cargo.toml "$@"
}
mkdir -p "$BINS"
if [ "${1:-}" = "fast" ]; then
  # Development iteration: no LTO. The binary goes to bins/dev/ and must not be used for reported numbers.
  nix develop .#interface -c env CARGO_TARGET_DIR="$TARGET" cargo build --profile fast --manifest-path crates/calibration/Cargo.toml
  mkdir -p "$BINS/dev"
  cp -f "$TARGET/fast/calibration" "$BINS/dev/calibration"
  cp -f "$TARGET/fast/calibration-physics" "$BINS/dev/calibration-physics-default"
  exit 0
fi
build
cp -f "$TARGET/release/calibration" "$BINS/calibration"
cp -f "$TARGET/release/calibration-physics" "$BINS/calibration-physics-default"
if [ "${1:-}" = "physics" ]; then
  # 8 lanes in single precision; the old engine with its SIMD switch on.
  build --bin calibration-physics --features physics-wide
  cp -f "$TARGET/release/calibration-physics" "$BINS/calibration-physics-wide"
  # Cross-platform determinism (libm, scalar glam): the first design's configuration.
  build --bin calibration-physics --features physics-determinism
  cp -f "$TARGET/release/calibration-physics" "$BINS/calibration-physics-determinism"
  # Plain x86-64 code (SSE2 only), to see what the wider instruction sets of this CPU buy.
  nix develop .#interface -c env CARGO_TARGET_DIR="$TARGET" RUSTFLAGS="-C target-cpu=x86-64" \
    cargo build --release --manifest-path crates/calibration/Cargo.toml --bin calibration-physics
  cp -f "$TARGET/release/calibration-physics" "$BINS/calibration-physics-baseline"
  # Restore the default-configuration binary in release/.
  build
fi
ls -la "$BINS"
