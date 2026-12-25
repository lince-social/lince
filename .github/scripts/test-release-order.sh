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
      printf '{"revision":"%s"}' "$published" > "${!#}"
      ;;
    "release download main-binary --repo $GH_REPO -p lince-flake.tar.gz -D "*)
      mkdir -p "$HOME/lince"
      printf '{"revision":"%s"}' "$published" > "$HOME/lince/binary.json"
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
  if bash .github/scripts/release-order.sh "$channel" > "$scratch/log" 2>&1; then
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
