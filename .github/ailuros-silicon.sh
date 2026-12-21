#!/usr/bin/env bash
# Exercise the same two read-only kit probes used when a person selects the tools.
set -euo pipefail
mkdir -p "$RUNNER_TEMP/out"
log="$RUNNER_TEMP/out/silicon-reference.log"
prefix=/nix/store/6qbn5zjnnnyna6md4rsmiqw4y26y8556-openroad-26Q3
nix copy --from https://cache.nixos.org "$prefix"
hash=$(nix-store --query --hash "$prefix")
echo "$prefix $hash" | tee "$log"
[[ $hash == sha256:14vl9m21fdhc8q16d9z84f315xd2jj5z2qigs1sh8zr8cxrfjwql ]]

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

# The Nix GUI launchers are shell scripts. Grant the exact linked executables
# their reviewed basenames without granting a shell or a PATH to either job.
mkdir -m 700 "$scratch/bin"
for tool in openroad sta; do
    install -m 0555 "$prefix/bin/.$tool-wrapped" "$scratch/bin/$tool"
    sha256sum "$scratch/bin/$tool" | tee -a "$log"
done

# The platform is explicitly for testing. Verify every view and its license
# before giving it to the fixture. Never publish the library as a product asset.
platform=https://raw.githubusercontent.com/The-OpenROAD-Project/OpenROAD-flow-scripts/bf9f1d2b54e0a34cd87dc9c09b47aa2719a8d15b/flow/platforms/nangate45
mkdir -m 700 "$scratch/kit"
while read -r expected file path; do
    curl --fail --silent --show-error --retry 4 --max-time 90 "$platform/$path" -o "$scratch/kit/$file"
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
