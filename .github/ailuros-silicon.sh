#!/usr/bin/env bash
# Exercise the same two read-only kit probes used when a person selects the tools.
set -euo pipefail
mkdir -p "$RUNNER_TEMP/out"
log="$RUNNER_TEMP/out/silicon-reference.log"
scratch=$(mktemp -d)
nix run .#ailuros-silicon -- "$scratch/bin" | tee "$log"

harness=${LINCE_REFERENCE_HARNESS:?missing shared reference harness}
test -x "$harness"
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_CACHE_HOME="$scratch/cache" XDG_STATE_HOME="$scratch/state" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
export RUST_MIN_STACK=33554432

# The platform is explicitly for testing. Verify every view and its license
# before giving it to the fixture. Never publish the library as a product asset.
repository=The-OpenROAD-Project/OpenROAD-flow-scripts
revision=bf9f1d2b54e0a34cd87dc9c09b47aa2719a8d15b
platform=flow/platforms/nangate45
mkdir -m 700 "$scratch/kit"
while read -r expected file path; do
    options=(--fail --silent --show-error --retry 2 --max-time 90 -o "$scratch/kit/$file")
    if ! curl "${options[@]}" "https://raw.githubusercontent.com/$repository/$revision/$platform/$path"; then
        curl "${options[@]}" -H 'Accept: application/vnd.github.raw+json' \
            "https://api.github.com/repos/$repository/contents/$platform/$path?ref=$revision"
    fi
    echo "$expected  $scratch/kit/$file" | sha256sum -c - | tee -a "$log"
done <<'VIEWS'
834a79295054cd4209178d1bade67c353863c47bb4b3c22ee38b862b7cec37f2 technology.lef lef/NangateOpenCellLibrary.tech.lef
840b01e500826096d1edcc752350834da647fdbf360798f243f8122b52b357c3 cells.lef lef/NangateOpenCellLibrary.macro.lef
8d540a4d4cf6d09d27c87ad067857a9c0c2eeb023ab7a56e058cd3113db4e9b1 typical.lib lib/NangateOpenCellLibrary_typical.lib
2f65fafbe2c704b378563c53a680b93cef080c2799997019d43df7d1e5a563e9 rcx.rules rcx_patterns.rules
0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594 LICENSE LICENSE
VIEWS

version=$(dpkg-query -W -f='${Version}' iverilog)
version=${version%%-*}
[[ $version == 12.0 ]]
bash .github/ailuros-workers.sh env LINCE_SILICON_BIN="$scratch/bin" \
    LINCE_SILICON_KIT="$scratch/kit" LINCE_ICARUS_VERSION="$version" "$harness" \
    --ignored driver::ailuros_project::tools::known::silicon::tests:: \
    driver::ailuros_project::logic::physical::reference::registered_handoff_with_icarus \
    driver::ailuros_project::logic::physical::reference::flow:: \
    --test-threads=1 --show-output 2>&1 | tee -a "$log"
grep -F 'registered_handoff_with_icarus ... ok' "$log"
grep -F 'route_and_time_registered_pixels ... ok' "$log"
grep -F 'placed_buffer_with_openroad ... ok' "$log"
grep -F 'intrinsic_buffer_slack_with_opensta ... ok' "$log"
