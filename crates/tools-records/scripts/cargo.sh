#!/usr/bin/env bash
# Cargo for the Records workstream (07-workstreams.md §3–4) through the shared guard
# (`.agents/reports/interface-architecture/tools/cargo-guarded.sh`): in the development shell,
# with target/next-records and two jobs (builds run at idle priority); the guard checks the
# measuring lock inside the shell, immediately before cargo starts, and waits under a command line
# that names itself, not cargo.
#
#   crates/tools-records/scripts/cargo.sh test -p lince-tools-records
set -eu
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO"
exec nix develop .#interface -c env CARGO_TARGET_DIR="$REPO/target/next-records" CARGO_BUILD_JOBS=2 \
  "$REPO/.agents/reports/interface-architecture/tools/cargo-guarded.sh" records "$@"
