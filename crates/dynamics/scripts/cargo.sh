#!/usr/bin/env bash
# Runs cargo for this workstream through the shared build guard (07-workstreams.md §3–4): in the
# development shell, with target/next-dynamics and two jobs; the guard waits while another
# workstream holds the measuring lock. Usage: cargo.sh <cargo arguments...>
set -eu
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO"
exec nix develop .#interface -c env CARGO_TARGET_DIR="$REPO/target/next-dynamics" CARGO_BUILD_JOBS=2 \
  "$REPO/.agents/reports/interface-architecture/tools/cargo-guarded.sh" dynamics "$@"
