#!/usr/bin/env bash
# Cargo for the Life workstream (07-workstreams.md §3–4) through the shared guard
# (`.agents/reports/interface-architecture/tools/cargo-guarded.sh`): in the development shell,
# with target/next-life and two jobs (builds run at idle priority in `lince-builds.slice`); the
# guard checks the measuring lock inside the shell, immediately before cargo starts, and waits
# under a command line that names itself, not cargo.
#
#   crates/tools-life/scripts/cargo.sh test -p lince-tools-life
#   ENGINE=1 crates/tools-life/scripts/cargo.sh check -p lince-interface   (crates that need the engine)
set -eu
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO"
WRAP=()
if [ "${ENGINE:-0}" = 1 ]; then
  WRAP=(RUSTC_WORKSPACE_WRAPPER="$REPO/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh")
fi
exec nix develop .#interface -c env "${WRAP[@]}" CARGO_TARGET_DIR="$REPO/target/next-life" CARGO_BUILD_JOBS=2 \
  "$REPO/.agents/reports/interface-architecture/tools/cargo-guarded.sh" life "$@"
