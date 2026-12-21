#!/usr/bin/env bash
# Same optional offline programs as the installation instructions. The worker
# receives sealed circuit inputs and has no programming or transport adapter.
set -euo pipefail
mkdir -p "$RUNNER_TEMP/out"
log="$RUNNER_TEMP/out/fpga-reference.log"
tools=$(nix develop .#ailuros-fpga --command bash -eu -s <<'PROGRAMS'
  for tool in yosys nextpnr-ice40 icepack; do
      realpath "$(command -v "$tool")"
  done
PROGRAMS
)
mapfile -t paths <<< "$tools"
[[ ${#paths[@]} == 3 ]]
[[ ${paths[0]} == /nix/store/*-yosys-0.62/bin/yosys ]]
[[ ${paths[1]} == /nix/store/*-nextpnr-0.10/bin/nextpnr-ice40 ]]
[[ ${paths[2]} == /nix/store/*-icestorm-0-unstable-2025-06-03/bin/icepack ]]
sha256sum "${paths[@]}" | tee "$log"
version=$(dpkg-query -W -f='${Version}' iverilog)
version=${version%%-*}
[[ $version == 12.0 ]]

harness=$(cargo test --locked -p lince-interface --lib --no-run \
  --message-format=json-render-diagnostics | jq -ers '
    [ .[] | select(.reason == "compiler-artifact" and .target.name == "lince_interface")
      | .executable | select(. != null) ] |
    if length == 1 then first else error("missing or ambiguous interface harness") end')
test -x "$harness"
scratch=$(mktemp -d)
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_CACHE_HOME="$scratch/cache" XDG_STATE_HOME="$scratch/state" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
export RUST_MIN_STACK=33554432

bash .github/ailuros-workers.sh env LINCE_ICARUS_VERSION="$version" \
    LINCE_YOSYS_BIN="${paths[0]%/*}" LINCE_NEXTPNR_BIN="${paths[1]%/*}" \
    LINCE_ICEPACK_BIN="${paths[2]%/*}" "$harness" --ignored \
    driver::ailuros_project::logic::physical::reference::fpga:: \
    --test-threads=1 --show-output 2>&1 | tee -a "$log"
for test in xor_cell_with_yosys xor_pads_with_nextpnr empty_image_with_icepack \
    registered_ice40_build_repeats_without_adopting_unwired_hardware; do
    grep -F "$test ... ok" "$log"
done
