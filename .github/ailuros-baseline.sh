#!/usr/bin/env bash
# Fetch the matching optimized driver from an explicitly named earlier run.
# Do this in its own step so the token never reaches either measured program.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && $GITHUB_REF == refs/heads/main ]]
[[ $BASELINE_RUN =~ ^[1-9][0-9]*$ && $BASELINE_RUN != "$GITHUB_RUN_ID" ]]
[[ $GROUP == scale-audit || $GROUP == scale-release ]]
base=$RUNNER_TEMP/authoring-baseline
mkdir -p "$base" "$RUNNER_TEMP/out"
cd "$base"

gh api "repos/$GITHUB_REPOSITORY/actions/runs/$BASELINE_RUN" > run.json
jq -e --arg repo "$GITHUB_REPOSITORY" '
    .repository.full_name == $repo and .head_repository.full_name == $repo and
    .event == "workflow_dispatch" and .path == ".github/workflows/ailuros.yml" and
    .head_branch == "main" and (.head_sha | test("^[0-9a-f]{40}$"))
' run.json >/dev/null
sha=$(jq -r .head_sha run.json)
[[ $sha != "$GITHUB_SHA" ]]
gh api "repos/$GITHUB_REPOSITORY/actions/runs/$BASELINE_RUN/jobs?per_page=100" |
    jq -e --arg name "$GROUP" '
        [.jobs[] | select(.name == $name)] | length == 1 and .[0].conclusion == "success"
    ' >/dev/null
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
