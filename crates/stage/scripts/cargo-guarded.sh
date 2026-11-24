#!/usr/bin/env bash
# Cargo for the Stage workstream under the measuring-lock rule (07-workstreams.md §4). Run it
# inside the dev shell, so the check happens immediately before cargo starts:
#
#   nix develop .#interface -c bash crates/stage/scripts/cargo-guarded.sh test -p lince-stage
#
# Waits while a measuring lock younger than 30 minutes exists, whoever holds it: a foreign lock
# must not be compiled under, and this workstream's own lock means its measurement is running.
lock=/home/user/git/lince-social/lince/target/.measuring.lock
while [ -e "$lock" ]; do
  age=$(( $(date +%s) - $(stat -c %Y "$lock" 2>/dev/null || date +%s) ))
  [ "$age" -ge 1800 ] && break
  sleep 5
done
export CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-stage CARGO_BUILD_JOBS=2
exec cargo "$@"
