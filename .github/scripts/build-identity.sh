#!/usr/bin/env bash
set -euo pipefail

jq -L institute/packaging/linux -es \
  --arg revision "$GITHUB_SHA" --arg target "$BUILD_TARGET" --arg mode "$1" \
  'include "build-info"; desktop_build($revision; $target; $mode)' "$2" >/dev/null
