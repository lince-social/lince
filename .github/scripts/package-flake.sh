#!/usr/bin/env bash
set -euo pipefail

artifacts=release-artifacts
target=x86_64-unknown-linux-gnu
name=lince-$target.tar.gz
asset=$artifacts/$name
[[ $ROLLING_TAG =~ ^rolling-[0-9]+-[0-9]+$ ]]
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
[[ -n $version && -n ${GITHUB_SHA:-} && -n ${GITHUB_REPOSITORY:-} ]]
temporary=$(mktemp -d)
trap 'rm -rf -- "$temporary"' EXIT
root=$temporary/lince
mkdir -p "$root/institute"
tar -xOf "$asset" lince/build-info.json > "$temporary/build-info.json"
jq -L institute/packaging/linux -es 'include "build-info"; institute_release' "$temporary/build-info.json" >/dev/null
jq -e --arg version "$version" --arg revision "$GITHUB_SHA" --arg target "$target" \
  '.version == $version and .revision == $revision and .target == $target' "$temporary/build-info.json" >/dev/null
digest=$(sha256sum "$asset" | cut -d ' ' -f1)
url="https://github.com/$GITHUB_REPOSITORY/releases/download/$ROLLING_TAG/$name"
jq -e --arg revision "$GITHUB_SHA" --arg url "$url" --arg digest "$digest" --arg target "$target" '
  .revision == $revision and .channel == "rolling" and
  any(.assets[]; .target == $target and .kind == "desktop" and .url == $url and .sha256 == $digest)
' "$artifacts/lince-update.json" >/dev/null
checksum=$(printf '%s' "$digest" | xxd -r -p | base64 -w0)
jq --arg url "$url" --arg hash "sha256-$checksum" '{features,target,version,revision} + {url:$url,hash:$hash}' "$temporary/build-info.json" > "$root/binary.json"
cp flake.nix flake.lock Cargo.toml rust-toolchain.toml LICENSE COPYING "$root/"
cp -R institute/trails "$root/institute/"
cp -R institute/packaging "$root/institute/"
tar -czf "$artifacts/lince-flake.tar.gz" -C "$temporary" lince
tar -tzf "$artifacts/lince-flake.tar.gz" lince/institute/packaging/nixos/configuration.nix >/dev/null
printf '%s  lince-flake.tar.gz\n' "$(sha256sum "$artifacts/lince-flake.tar.gz" | cut -d ' ' -f1)" > "$artifacts/lince-flake.tar.gz.sha256"
