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

# Fiote runs its own drawing cases against the same Mesa image.
if [[ ${1:-} == --image-only ]]; then exit 0; fi
group=${2:-both}

# A plain docker run has a read-only cgroup tree and blocks the worker's
# namespaces. Use the installed-suite sandbox on hosted runners so the
# unchanged executable can start a bounded job during a painted case.
if [[ ${GITHUB_ACTIONS:-} == true ]]; then
    scratch=$(mktemp -d)
    cleanup() {
        if [[ -n ${container:-} ]]; then docker rm "$container" >/dev/null; fi
        if [[ -n ${restore_userns:-} ]]; then
            sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns="$restore_userns"
        fi
        chmod -R u+w "$scratch"
        rm -rf -- "$scratch"
    }
    trap cleanup EXIT
    if ! command -v bwrap >/dev/null; then
        bash .github/actions/linux-build/ubuntu.sh --update bubblewrap
    fi
    if [[ -e /proc/sys/kernel/apparmor_restrict_unprivileged_userns ]]; then
        restore_userns=$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns)
        sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
    fi
    root=$scratch/root
    bin=$scratch/bin
    reports=$RUNNER_TEMP/desktop-reports
    mkdir -p "$bin" "$root" "$reports"
    container=$(docker create --network none lince-desktop-test /bin/true)
    docker export "$container" | tar --no-same-owner --exclude='dev/*' -xf - -C "$root"
    install -m755 "$1" "$bin/lince"
    kernel=$(dirname "$1")/lince-cad-brepkit
    if [[ -x "$kernel" ]]; then install -m755 "$kernel" "$bin/"; fi
    install -m755 .github/test-linux.sh "$root/test.sh"
    mkdir -p "$root/crates/radio"
    cp -R crates/radio/tests "$root/crates/radio/"
    bash .github/ailuros-workers.sh bash .github/ailuros-installed.sh \
        --isolated "$root" "$bin" "$reports" "$group" "" "$GITHUB_SHA" <<'INSIDE'
set -euo pipefail
cd /
export LINCE_DESKTOP_REPORTS=/reports
exec bash /test.sh /opt/lince/bin/lince "$MODE"
INSIDE
    exit
fi

docker run --rm --network none --user "$(id -u):$(id -g)" --env HOME=/tmp \
    --mount "type=bind,source=$(realpath "$1"),target=/usr/local/bin/lince,readonly" \
    --mount "type=bind,source=$PWD/.github/test-linux.sh,target=/test.sh,readonly" \
    --mount "type=bind,source=$PWD/crates/radio/tests,target=/crates/radio/tests,readonly" \
    lince-desktop-test bash /test.sh /usr/local/bin/lince "$group"
