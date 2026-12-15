#!/usr/bin/env bash
set -euo pipefail

test "$GITHUB_ACTIONS" = true
case "$1" in requirements|memory|workflow|motion|live|studies|media|proxy|adoption|idle) ;; *) exit 2 ;; esac
test "$(cat target/isolated/revision)" = "$2"
(cd target/isolated && sha256sum --check SHA256SUMS)

# Use the same pinned image as test-desktop. Ubuntu's Lavapipe lacks
# exportable SYNC_FD fences. Only package installation needs the network.
image=$(sed -n 's/^FROM //p' .github/test-desktop.sh)
[[ "$image" =~ ^debian:sid-slim@sha256:[0-9a-f]{64}$ ]]
docker build --tag lince-geist-display --build-arg BASE="$image" - <<'DOCKERFILE'
ARG BASE
FROM ${BASE}
RUN apt-get update && apt-get install -y --no-install-recommends \
    libseat1 libudev1 libinput10 libxkbcommon0 libpipewire-0.3-0t64 \
    libdbus-1-3 libasound2t64 libvulkan1 mesa-vulkan-drivers python3 python3-pil \
    libwayland-client0 libwayland-server0 libpulse0 libfontconfig1 fonts-dejavu-core \
    ca-certificates xkb-data && rm -rf /var/lib/apt/lists/* && \
    dpkg --compare-versions "$(dpkg-query -W -f='${Version}' mesa-vulkan-drivers)" ge 26.3
DOCKERFILE

mkdir target/display-evidence
docker run --rm --network none --user "$(id -u):$(id -g)" --workdir /trial \
    --env HOME=/tmp --env GITHUB_ACTIONS=true \
    --mount "type=bind,source=$FIXTURES,target=/trial/.github/park-fixtures/geist,readonly" \
    --mount "type=bind,source=$PWD/crates/interface/cases,target=/trial/crates/interface/cases,readonly" \
    --mount "type=bind,source=$PWD/target/isolated,target=/bundle,readonly" \
    --mount "type=bind,source=$PWD/target/display-evidence,target=/trial/target" \
    lince-geist-display bash -eu -c '
        dpkg-query -W mesa-vulkan-drivers
        ldd /bundle/lince
        exec python3 -IB .github/park-fixtures/geist/run.py --host software --suite "$1" --short \
            --bundle /bundle --revision "$2" --out "target/rehearsal-$1"
    ' rehearsal "$1" "$2"
