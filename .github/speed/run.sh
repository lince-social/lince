#!/usr/bin/env bash
# Runs speed cases headless (the GPU's headless output, pictures read back) on the Vulkan driver
# VK_DRIVER_FILES names (lavapipe on CI), without validation layers, with HOME and every XDG_*
# directory in a scratch directory:
#
#   .github/speed/run.sh <lince-interface binary> <report.json> <case files...>
#
# Each case runs in a process of its own on a temporary Cell (`lince-interface drive`); the report
# records every step's time, frames and CPU, and each sleep of a second or more the CPU and
# wakeups by thread and the resident memory. `.github/speed/summary.py <report.json>` reads it.
set -euo pipefail
bin=$(realpath "$1")
report=$(realpath -m "$2")
shift 2
: "${VK_DRIVER_FILES:?set VK_DRIVER_FILES to the lavapipe ICD}"
scratch=${SPEED_SCRATCH:-${RUNNER_TEMP:-/tmp}/lince-speed}
mkdir -p "$scratch"/{home,config,data,cache,state,runtime,tmp,stage-cache}
chmod 700 "$scratch/runtime"
cases=()
for case in "$@"; do cases+=("$(realpath "$case")"); done
exec env \
    -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u DISPLAY -u XAUTHORITY -u DBUS_SESSION_BUS_ADDRESS \
    -u XDG_SESSION_TYPE -u XDG_CURRENT_DESKTOP -u XDG_SESSION_DESKTOP -u XDG_SEAT -u XDG_VTNR -u XDG_SESSION_ID \
    -u NIRI_SOCKET -u SWAYSOCK -u LINCE_INTERFACE_DATA -u VK_ICD_FILENAMES -u VK_ADD_DRIVER_FILES -u LINCE_STAGE_VULKAN_DRIVER \
    -u VK_INSTANCE_LAYERS -u VK_LAYER_PATH \
    HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data" XDG_CACHE_HOME="$scratch/cache" \
    XDG_STATE_HOME="$scratch/state" XDG_RUNTIME_DIR="$scratch/runtime" XDG_CONFIG_DIRS="$scratch/config" TMPDIR="$scratch/tmp" \
    LINCE_STAGE_CACHE_DIR="$scratch/stage-cache" \
    "$bin" drive --host headless --limit 300 --report "$report" "${cases[@]}"
