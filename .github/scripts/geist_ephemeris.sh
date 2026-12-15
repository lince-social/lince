#!/usr/bin/env bash
# Only the planetary study needs a large external input. The worker pins
# the same byte count and digest in laboratory/src/planet_position.rs.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true ]]
sha=c1c7feeab882263fc493a9d5a5b2ddd71b54826cdf65d8d17a76126b260a49f2
tmp=$(mktemp "$RUNNER_TEMP/de440s.XXXXXXXX")
trap 'rm -f "$tmp"' EXIT
for url in https://naif.jpl.nasa.gov/pub/naif/generic_kernels/spk/planets/de440s.bsp \
           https://ssd.jpl.nasa.gov/ftp/eph/planets/bsp/de440s.bsp; do
    if curl --fail --location --proto '=https' --connect-timeout 12 --max-time 90 \
        --retry 2 --max-filesize 32726016 --silent --show-error "$url" -o "$tmp" &&
        [[ $(stat -c %s "$tmp") == 32726016 ]] &&
        printf '%s  %s\n' "$sha" "$tmp" | sha256sum -c -; then
        chmod 400 "$tmp"
        mv "$tmp" "$RUNNER_TEMP/de440s.bsp"
        exit 0
    fi
done
echo "::error::The planetary position study requires the pinned DE440s kernel."
exit 1
