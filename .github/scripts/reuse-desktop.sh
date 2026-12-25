#!/usr/bin/env bash
set -euo pipefail

mode=$1
requested=${2:-}
locate=false
if [[ $requested == --locate ]]; then
  locate=true
  requested=
fi
case "$mode" in
  debug) workflow=development.yml; name=lince-desktop-debug; destination=target/debug ;;
  release) workflow=build.yml; name=lince-binary-artifacts-$BUILD_TARGET; destination=target/$BUILD_TARGET/release ;;
  *) exit 1 ;;
esac
[[ -z "$requested" || "$requested" =~ ^[0-9]+$ ]]
[[ $GITHUB_SHA =~ ^[a-f0-9]{40}$ && $BUILD_TARGET == x86_64-unknown-linux-gnu ]]
api=repos/$GITHUB_REPOSITORY/actions
runs=$(gh api "$api/workflows/$workflow/runs?head_sha=$GITHUB_SHA&per_page=50" |
  jq -r --arg sha "$GITHUB_SHA" --arg repo "$GITHUB_REPOSITORY" --arg id "$requested" '
    .workflow_runs[] | select(.head_sha == $sha and .head_repository.full_name == $repo)
    | select(.event == "push" or .event == "workflow_dispatch")
    | select($id == "" or (.id | tostring) == $id) | .id')
for run in $runs; do
  record=$(gh api "$api/runs/$run/artifacts?per_page=100" |
    jq -r --arg name "$name" 'first(.artifacts[] | select(.name == $name and .expired == false) |
      [.id, .digest] | @tsv) // empty')
  [[ -n "$record" ]] || continue
  read -r artifact digest <<< "$record"
  [[ $artifact =~ ^[0-9]+$ && $digest =~ ^sha256:[0-9a-f]{64}$ ]]
  if [[ $locate == true ]]; then
    echo "run=$run" >> "$GITHUB_OUTPUT"
    exit 0
  fi
  scratch=$(mktemp -d)
  trap 'rm -rf -- "$scratch"' EXIT
  archive=$scratch/desktop.zip
  gh api "$api/artifacts/$artifact/zip" > "$archive"
  printf '%s  %s\n' "${digest#sha256:}" "$archive" | sha256sum --check --strict
  if [[ $mode == debug ]]; then
    unzip -p "$archive" debug-build-info.json > "$scratch/info.json"
    unzip -p "$archive" lince > "$scratch/lince"
  else
    package=lince-$BUILD_TARGET.tar.gz
    unzip -p "$archive" "$package" > "$scratch/$package"
    expected=$(unzip -p "$archive" "$package.sha256")
    [[ "$expected" == "$(sha256sum "$scratch/$package" | cut -d ' ' -f1)  $package" ]]
    mkdir "$scratch/package"
    tar -xf "$scratch/$package" -C "$scratch/package" lince/revision lince/build-info.json lince/bin/lince lince/bin/lince-cad-brepkit
    [[ $(<"$scratch/package/lince/revision") == "$GITHUB_SHA" ]]
    mv "$scratch/package/lince/build-info.json" "$scratch/info.json"
    mv "$scratch/package/lince/bin/"{lince,lince-cad-brepkit} "$scratch/"
  fi
  bash .github/scripts/build-identity.sh "$mode" "$scratch/info.json"
  for binary in "$scratch"/lince "$scratch"/lince-cad-brepkit; do
    if [[ $mode == debug && $binary == */lince-cad-brepkit ]]; then continue; fi
    [[ $(od -An -tx1 -N4 "$binary" | tr -d ' \n') == 7f454c46 ]]
    install -Dm755 "$binary" "$destination/$(basename "$binary")"
  done
  if [[ $mode == release ]]; then mv "$scratch/$package" "$RUNNER_TEMP/$package"; fi
  echo "Reused $mode desktop from $workflow run $run for $GITHUB_SHA" | tee -a "$GITHUB_STEP_SUMMARY"
  echo "found=true" >> "$GITHUB_OUTPUT"
  exit 0
done
if [[ -n "$requested" ]]; then
  echo "::error::No $name for $GITHUB_SHA in $workflow run $requested"
  exit 1
fi
echo "found=false" >> "$GITHUB_OUTPUT"
