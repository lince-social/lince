#!/usr/bin/env bash
# Runs cargo for this workstream: in the development shell, with target/next-dynamics and two
# jobs (07-workstreams.md §3). Inside the shell, immediately before cargo starts, it waits while
# a measuring lock that does not name this workstream exists and is younger than 30 minutes —
# whatever its format (07-workstreams.md §4; checking before the shell's start-up would miss a
# lock taken meanwhile). Usage: cargo.sh <cargo arguments...>
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPO" && TARGET="$REPO/target/next-dynamics" exec nix develop .#interface -c bash -c '
  LOCK="$1"; shift
  age() { echo $(( $(date +%s) - $(stat -c %Y "$LOCK" 2>/dev/null || date +%s) )); }
  while [ -e "$LOCK" ] && ! grep -q "workstream=dynamics" "$LOCK" 2>/dev/null && [ "$(age)" -lt 1800 ]; do
    echo "cargo.sh: waiting for the measuring lock: $(head -c 100 "$LOCK" | tr "\n" " ")" >&2
    sleep 5
  done
  exec env CARGO_TARGET_DIR="$TARGET" CARGO_BUILD_JOBS=2 cargo "$@"
' cargo-sh "$REPO/target/.measuring.lock" "$@" 
