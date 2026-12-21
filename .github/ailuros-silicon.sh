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

bash .github/ailuros-workers.sh env LINCE_SILICON_BIN="$scratch/bin" "$harness" \
    --ignored driver::ailuros_project::tools::known::silicon::tests:: \
    --test-threads=1 --show-output 2>&1 | tee -a "$log"
grep -F 'placed_buffer_with_openroad ... ok' "$log"
grep -F 'intrinsic_buffer_slack_with_opensta ... ok' "$log"
