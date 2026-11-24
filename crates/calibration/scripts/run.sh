#!/usr/bin/env bash
# Run the calibration program inside the project's development shell, from the repository root.
#
#   run.sh [calibration arguments...]        e.g.  run.sh run --only fill/ --load 0 --out /tmp/fill.json
#
# For numbers that will be reported, go through the quiet-machine protocol instead:
#   quiet.sh measure <label> -- crates/calibration/scripts/run.sh run ...
# Development runs with the validation layer:
#   VALIDATION_LAYERS=/nix/store/...-vulkan-validation-layers-.../share/vulkan/explicit_layer.d run.sh run --validate --quick ...
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO"
BIN="${CALIBRATION_BIN:-$REPO/target/calibration/bins/calibration}"
[ -x "$BIN" ] || { echo "run.sh: $BIN not found; build first with crates/calibration/scripts/build.sh" >&2; exit 1; }
# Implicit Vulkan layers of the user's session (device selection, overlays) are kept out of the process.
if [ -n "${VALIDATION_LAYERS:-}" ]; then
  exec nix develop .#interface -c env VK_LOADER_LAYERS_DISABLE='~implicit~' VK_ADD_LAYER_PATH="$VALIDATION_LAYERS" "$BIN" "$@"
else
  exec nix develop .#interface -c env VK_LOADER_LAYERS_DISABLE='~implicit~' "$BIN" "$@"
fi
