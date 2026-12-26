#!/usr/bin/env bash
# Fetch the matching optimized driver from an explicitly named earlier run.
# Do this in its own step so the token never reaches either measured program.
set -euo pipefail
sha=$(bash .github/ailuros-scale-revision.sh "$BASELINE_RUN")
[[ $sha != "$1" ]]
base=$RUNNER_TEMP/authoring-baseline
mkdir -p "$base" "$RUNNER_TEMP/out"
cd "$base"

gh run download "$BASELINE_RUN" --repo "$GITHUB_REPOSITORY" -n "ailuros-logs-$GROUP" -D logs
grep -Fx "revision $sha" logs/program.log
grep -Fx "features $FEATURES" logs/program.log
for temp in cold warm; do
    grep -Fx "drive-authoring-cost-$temp 0" logs/status.txt
done
digest=$(awk '$2 == "target/release/lince-interface" && NF == 2 { print $1 }' logs/program.log)
[[ $digest =~ ^[0-9a-f]{64}$ ]]
gh run download "$BASELINE_RUN" --repo "$GITHUB_REPOSITORY" -n "ailuros-binaries-$GROUP" -D binaries
tar --zstd -xOf binaries/binaries.tar.zst target/release/lince-interface > program
printf '%s  program\n' "$digest" | sha256sum --check
chmod 500 program
{
    echo "baseline run $BASELINE_RUN"
    cat logs/program.log
} > "$RUNNER_TEMP/out/baseline.log"
