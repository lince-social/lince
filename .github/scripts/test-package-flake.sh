#!/usr/bin/env bash
set -euo pipefail

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
package="$PWD/.github/scripts/package-flake.sh"
mkdir -p "$scratch"/{institute/trails,lince,release-artifacts}
cp flake.nix flake.lock Cargo.toml rust-toolchain.toml LICENSE "$scratch/"
cp -R institute/packaging "$scratch/institute/"
cd "$scratch"

export GITHUB_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
export GITHUB_REPOSITORY=example/lince ROLLING_TAG=rolling-602-1
target=x86_64-unknown-linux-gnu
name=lince-$target.tar.gz
asset=release-artifacts/$name
url="https://github.com/$GITHUB_REPOSITORY/releases/download/$ROLLING_TAG/$name"
version=$(grep -m1 '^version = ' Cargo.toml | cut -d '"' -f2)
jq -n --arg version "$version" --arg revision "$GITHUB_SHA" --arg target "$target" \
  '{version:$version,revision:$revision,target:$target,optimized:true,instrumented:false,profile:"release",opt_level:"3",features:{ui:true,instinct:true,park:true,facade:true}}' > lince/build-info.json
tar -czf "$asset" lince
digest=$(sha256sum "$asset" | cut -d ' ' -f1)
jq -n --arg revision "$GITHUB_SHA" --arg url "$url" --arg sha256 "$digest" --arg target "$target" \
  '{channel:"rolling",revision:$revision,assets:[
    {target:"x86_64-pc-windows-msvc",kind:"desktop",url:"windows.zip",sha256:"other"},
    {target:$target,kind:"desktop",url:$url,sha256:$sha256},
    {target:"aarch64-apple-darwin",kind:"desktop",url:"macos.tar.gz",sha256:"other"}
  ]}' > release-artifacts/lince-update.json

bash "$package"
(cd release-artifacts && sha256sum -c lince-flake.tar.gz.sha256)
hash="sha256-$(openssl dgst -sha256 -binary "$asset" | base64 -w0)"
tar -xOf release-artifacts/lince-flake.tar.gz lince/binary.json |
  jq -e --arg url "$url" --arg hash "$hash" --arg target "$target" \
    '.url == $url and .hash == $hash and .target == $target and .features.park' >/dev/null
pin=$(jq -er '.nodes["lince-binary"] | select(.locked.url == .original.url) | .locked.url' flake.lock)
[[ $pin =~ /rolling-[0-9]+-[0-9]+/"$name"$ ]]
grep -Fq "\"$pin\"" flake.nix

reject() {
  if bash "$package" > "$scratch/log" 2>&1; then
    echo "Packaged a flake with $1" >&2
    exit 1
  fi
}

ROLLING_TAG=main-binary reject "a mutable tag"
ROLLING_TAG=rolling-602-2 reject "another release's manifest"
GITHUB_SHA=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb reject "another revision's binary"
mv institute/packaging/nixos/configuration.nix "$scratch/"
reject "a missing NixOS configuration"
mv "$scratch/configuration.nix" institute/packaging/nixos/
sed -i "s/\"target\": \"$target\"/\"target\": \"wrong\"/" release-artifacts/lince-update.json
reject "a different target claiming the Linux archive"
sed -i "s/\"target\": \"wrong\"/\"target\": \"$target\"/" release-artifacts/lince-update.json
sed -i "s/$digest/invalid/" release-artifacts/lince-update.json
reject "a mismatched binary digest"
echo "Nix flake packaging checks passed"
