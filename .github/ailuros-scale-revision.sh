#!/usr/bin/env bash
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && $GITHUB_REF == refs/heads/main ]]
[[ $1 =~ ^[1-9][0-9]*$ && $1 != "$GITHUB_RUN_ID" ]]
[[ $GROUP == scale-audit || $GROUP == scale-release ]]
route="repos/$GITHUB_REPOSITORY/actions/runs/$1"
revision=$(gh api "$route" | jq -er --arg repo "$GITHUB_REPOSITORY" --arg id "$1" '
    select((.id | tostring) == $id and .repository.full_name == $repo and
        .head_repository.full_name == $repo and
        .event == "workflow_dispatch" and .path == ".github/workflows/ailuros.yml" and
        .head_branch == "main" and (.head_sha | test("^[0-9a-f]{40}$"))) | .head_sha')
gh api "$route/jobs?per_page=100" |
    jq -e --arg name "$GROUP" --arg sha "$revision" '
        [.jobs[] | select(.name == $name)] |
        length == 1 and .[0].head_sha == $sha and .[0].conclusion == "success"
    ' >/dev/null
printf '%s\n' "$revision"
