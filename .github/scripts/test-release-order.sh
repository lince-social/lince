#!/usr/bin/env bash
set -euo pipefail

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache"
export GITHUB_OUTPUT="$scratch/output" GH_REPO=example/lince
export GITHUB_SHA=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
export previous=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
export next=cccccccccccccccccccccccccccccccccccccccc
export membership=ahead published="$previous"
export releases=$'v1.0\nrolling-601-1\nrolling-600-1\nmain-binary'
export ALL_DESKTOPS=false
script="$PWD/.github/scripts/release-order.sh"
cd "$scratch"

gh() {
  if [[ "${fail_request:-}" == "$1" ]]; then return 1; fi
  case "$*" in
    "api repos/$GH_REPO/compare/$GITHUB_SHA...main?"*) echo "$membership" ;;
    "api repos/$GH_REPO/contents/.github/workflows?ref=main "*) echo "${workflows:-same}" ;;
    "api repos/$GH_REPO/contents/.github/workflows?ref=$GITHUB_SHA "*) echo same ;;
    "api --paginate repos/$GH_REPO/releases?"*) echo "$releases" ;;
    "api repos/$GH_REPO/compare/$previous...$GITHUB_SHA?"*) echo ahead ;;
    "api repos/$GH_REPO/compare/$next...$GITHUB_SHA?"*) echo behind ;;
    "api repos/$GH_REPO/compare/$GITHUB_SHA...$GITHUB_SHA?"*) echo identical ;;
    "api repos/$GH_REPO/compare/"*) echo diverged ;;
    "release download rolling-601-1 --repo $GH_REPO -p lince-update.json -O "*)
      jq -n --arg revision "$published" --argjson targets "${targets:-[]}" \
        '{revision:$revision,assets:[$targets[] | {target:.}]}' > "${!#}"
      ;;
    "release download main-binary --repo $GH_REPO -p lince-flake.tar.gz -D "*)
      mkdir -p "$HOME/lince"
      printf '{"revision":"%s","url":"https://example/download/%s/lince-x86_64-unknown-linux-gnu.tar.gz"}' \
        "$published" "${pin:-rolling-601-1}" > "$HOME/lince/binary.json"
      tar -czf "${!#}/lince-flake.tar.gz" -C "$HOME" lince
      ;;
    *) echo "Unexpected request: $*" >&2; return 1 ;;
  esac
}
export -f gh

check() {
  local channel=$1 expected=$2 actual
  expected="action=$expected"
  if [[ -n "${3:-}" ]]; then expected="tag=$3"$'\n'"$expected"; fi
  : > "$GITHUB_OUTPUT"
  if bash "$script" "$channel" > "$scratch/log" 2>&1; then
    actual=$(< "$GITHUB_OUTPUT")
  else
    [[ ! -s "$GITHUB_OUTPUT" ]]
    actual=action=error
  fi
  if [[ "$actual" != "$expected" ]]; then
    cat "$scratch/log" >&2
    echo "$channel expected $expected, got $actual" >&2
    exit 1
  fi
}

for channel in rolling main-binary; do
  check "$channel" publish
  membership=identical check "$channel" publish
  published="$next" check "$channel" skip
  membership=diverged check "$channel" skip
  membership=behind check "$channel" skip
  releases=v1.0 check "$channel" create
  fail_request=api check "$channel" error
  fail_request=release check "$channel" error
  published=invalid check "$channel" error
  published=dddddddddddddddddddddddddddddddddddddddd check "$channel" error
  membership=unknown check "$channel" error
  echo "Release ordering checks passed for $channel"
done
workflows=new check rolling skip
workflows=new check main-binary publish
published="$GITHUB_SHA" check rolling skip rolling-601-1
published="$GITHUB_SHA" check main-binary skip

export ALL_DESKTOPS=true ROLLING_TAG=rolling-601-1 published="$GITHUB_SHA"
export targets='["x86_64-unknown-linux-gnu","x86_64-pc-windows-msvc","aarch64-apple-darwin","x86_64-apple-darwin"]'
mkdir release-artifacts
jq -n --argjson targets "$targets" '{assets:[$targets[] | {target:.}]}' > release-artifacts/lince-update.json
targets='["x86_64-unknown-linux-gnu"]' check rolling publish
targets='["x86_64-unknown-linux-gnu","x86_64-pc-windows-msvc"]' check rolling publish
check rolling skip rolling-601-1
ALL_DESKTOPS=false check rolling skip rolling-601-1
published="$next" check rolling skip
pin=rolling-600-1 check main-binary publish
check main-binary skip
ROLLING_TAG=rolling-600-1 check main-binary skip
ALL_DESKTOPS=false pin=rolling-600-1 check main-binary skip
published="$next" pin=rolling-600-1 check main-binary skip
echo "Same-revision desktop release ordering checks passed"
