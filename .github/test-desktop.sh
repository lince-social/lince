#!/usr/bin/env bash
set -euo pipefail

# Ubuntu 24.04's Lavapipe lacks exportable SYNC_FD fences. Keep building
# on Ubuntu, but run the unchanged executable on Mesa 26.3+ in isolation.
docker build --tag lince-desktop-test - <<'DOCKERFILE'
FROM debian:sid-slim@sha256:221cb1673dc474811ff69c5d40750ad1c7043b45df553072709a58328b6a156e
RUN apt-get update && apt-get install -y --no-install-recommends \
    libseat1 libudev1 libinput10 libxkbcommon0 libpipewire-0.3-0t64 \
    libdbus-1-3 libasound2t64 libvulkan1 mesa-vulkan-drivers python3 \
    ca-certificates xkb-data libfontconfig1 fonts-dejavu-core && rm -rf /var/lib/apt/lists/*
DOCKERFILE
docker run --rm --network none --user "$(id -u):$(id -g)" --env HOME=/tmp \
    --mount "type=bind,source=$(realpath "$1"),target=/usr/local/bin/lince,readonly" \
    --mount "type=bind,source=$PWD/.github/test-linux.sh,target=/test.sh,readonly" \
    --mount "type=bind,source=$PWD/crates/radio/tests,target=/crates/radio/tests,readonly" \
    lince-desktop-test bash /test.sh /usr/local/bin/lince
