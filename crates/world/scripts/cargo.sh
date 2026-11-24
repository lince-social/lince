#!/usr/bin/env bash
# Cargo for the World workstream: the development shell, target/next-world, two jobs, and the
# shared build guard of the new-core workstreams (07-workstreams.md §3–4), which waits inside the
# shell while another workstream holds the measuring lock.
#
#   crates/world/scripts/cargo.sh <cargo arguments...>
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO" && exec nix develop .#interface -c env CARGO_TARGET_DIR="$REPO/target/next-world" CARGO_BUILD_JOBS=2 \
  "$REPO/.agents/reports/interface-architecture/tools/cargo-guarded.sh" world "$@"
