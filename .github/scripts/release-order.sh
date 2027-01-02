#!/usr/bin/env bash
set -euo pipefail

channel=${1:?Expected rolling or main-binary}
[[ "$GITHUB_SHA" =~ ^[0-9a-f]{40}$ ]]

compare() {
  gh api "repos/$GH_REPO/compare/$1...$2?per_page=1" --jq '.status'
}

skip() {
  echo "::notice::$channel skipped for $GITHUB_SHA. $1"
  echo "action=skip" >> "$GITHUB_OUTPUT"
  exit 0
}

membership=$(compare "$GITHUB_SHA" main)
case "$membership" in
  ahead|identical) ;;
  behind|diverged) skip "The commit is no longer on main." ;;
  *) echo "Unexpected main comparison: $membership" >&2; exit 1 ;;
esac

workflow_tree() {
  gh api "repos/$GH_REPO/contents/.github/workflows?ref=$1" \
    --jq 'map([.name,.sha]) | sort | @json'
}

if [[ "$channel" == rolling && "$membership" == ahead ]]; then
  current=$(workflow_tree "$GITHUB_SHA")
  latest=$(workflow_tree main)
  [[ -n "$current" && -n "$latest" ]]
  if [[ "$current" != "$latest" ]]; then
    skip "Workflows on main have changed since this build."
  fi
fi

tags=$(gh api --paginate "repos/$GH_REPO/releases?per_page=100" --jq '.[] | select(.draft == false) | .tag_name')
tag=$(awk '/^rolling-/ {print; exit}' <<< "$tags")
if [[ "$channel" == main-binary ]]; then
  [[ $ROLLING_TAG =~ ^rolling-[0-9]+-[0-9]+$ && -n "$tag" ]]
  [[ "$tag" == "$ROLLING_TAG" ]] || skip "The current rolling release is $tag."
  if grep -Fxq main-binary <<< "$tags"; then
    echo "action=publish" >> "$GITHUB_OUTPUT"
  else
    echo "action=create" >> "$GITHUB_OUTPUT"
  fi
  exit 0
fi
[[ "$channel" == rolling ]]

if [[ -z "$tag" ]]; then
  echo "action=create" >> "$GITHUB_OUTPUT"
  exit 0
fi

temporary=$(mktemp -d)
trap 'rm -rf -- "$temporary"' EXIT
gh release download "$tag" --repo "$GH_REPO" -p lince-update.json -O "$temporary/release.json"
published=$(jq -er '.revision' "$temporary/release.json")
if [[ ! "$published" =~ ^[0-9a-f]{40}$ ]]; then
  echo "Invalid published revision for $tag" >&2
  exit 1
fi
status=$(compare "$published" "$GITHUB_SHA")
case "$status" in
  ahead) echo "action=publish" >> "$GITHUB_OUTPUT" ;;
  identical)
    [[ "$tag" =~ ^rolling-[0-9]+-[0-9]+$ ]]
    if [[ ${ALL_DESKTOPS:-false} == true ]]; then
      missing=$(jq -er --slurpfile requested release-artifacts/lince-update.json '
        ([$requested[0].assets[].target] - [.assets[].target]) | length
      ' "$temporary/release.json")
      if ((missing > 0)); then
        echo "action=publish" >> "$GITHUB_OUTPUT"
        exit 0
      fi
    fi
    echo "tag=$tag" >> "$GITHUB_OUTPUT"
    skip "Revision $published is already published."
    ;;
  behind) skip "The published revision $published is newer." ;;
  *) echo "Cannot establish release order for $published and $GITHUB_SHA ($status)" >&2; exit 1 ;;
esac
