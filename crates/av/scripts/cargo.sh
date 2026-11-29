#!/usr/bin/env bash
# Cargo for the Media workstream (07-workstreams.md §3–4) through the shared guard
# (`.agents/reports/interface-architecture/tools/cargo-guarded.sh`): in the development shell,
# with target/next-media and two jobs (builds run at idle priority in `lince-builds.slice`); the
# guard checks the measuring lock inside the shell, immediately before cargo starts.
#
#   crates/av/scripts/cargo.sh test -p lince-av
#   ENGINE=1 crates/av/scripts/cargo.sh check -p lince-interface     (crates that need the engine)
#   SNAP=<dir> crates/av/scripts/cargo.sh check -p lince-av     (a commit's own tree: check only,
#                                                                 into target/next-media-snap)
set -eu
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO"
WRAP=()
if [ "${ENGINE:-0}" = 1 ]; then
  WRAP=(RUSTC_WORKSPACE_WRAPPER="$REPO/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh")
fi
TARGET="$REPO/target/next-media"
MANIFEST=()
if [ -n "${SNAP:-}" ]; then
  # A snapshot never shares a target directory with the shared tree, and is checked only.
  case "${1:-}" in check) ;; *) echo "a snapshot is for cargo check only" >&2; exit 2 ;; esac
  TARGET="$REPO/target/next-media-snap"
  MANIFEST=(--manifest-path "$SNAP/Cargo.toml")
fi
SUB="$1"; shift
exec nix develop .#interface -c env "${WRAP[@]}" CARGO_TARGET_DIR="$TARGET" CARGO_BUILD_JOBS=2 \
  "$REPO/.agents/reports/interface-architecture/tools/cargo-guarded.sh" media "$SUB" "${MANIFEST[@]}" "$@"
