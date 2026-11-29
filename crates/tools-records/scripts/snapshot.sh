#!/usr/bin/env bash
# Checks the Records workstream's crates from a clean snapshot of a commit (07-workstreams.md
# §4): no other workstream's uncommitted work gets in, and a commit's own tree is shown to
# compile.
#
#   snapshot.sh <rev> [--over <dir>] [cargo check arguments...]
#
#   snapshot.sh HEAD -p lince-tools-records -p lince-interface --tests
#   snapshot.sh HEAD --over "$(DRY=1 scripts/commit.sh msg.txt -- <paths> | tail -1)" -p lince-interface --tests
#
# With no arguments it checks `-p lince-tools-records -p lince-interface --tests`.
#
# The snapshot is a source tree, so it lives outside target/ (AGENTS.md), in SNAP_DIR (default:
# this session's temporary directory). It is one directory, refreshed in place: `git archive
# <rev>` into a scratch directory, rsync --checksum --delete over the snapshot, and every file
# that changed is touched, so cargo rebuilds exactly what changed (an archive dates every file at
# its commit). `--over <dir>` then lays the files of a commit not made yet over it (the tree
# `DRY=1 commit.sh` prints), touched the same way. Cargo runs from the repository, in its
# development shell, through the shared guard, into target/next-records-snap — never the shared
# tree's target directory (cargo would share one artifact per crate between the two).
#
# target/next-records-snap is for `cargo check` only (07 §4: no tests, no builds, no examples
# there; a second build tree per workstream filled the disk on 27 November). Tests and measured
# binaries are built in the shared tree's directory (`scripts/cargo.sh`, target/next-records);
# `scripts/measure.sh` records the tree a measured binary was built from.
set -euo pipefail
root=$(git rev-parse --show-toplevel)
rev=$(git -C "$root" rev-parse --verify "${1:?usage: snapshot.sh <rev> [--over <dir>] [cargo check arguments...]}^{commit}")
shift
over=
if [ "${1:-}" = "--over" ]; then
  over=${2:?--over needs a directory}
  shift 2
fi
[ $# -gt 0 ] || set -- -p lince-tools-records -p lince-interface --tests
case "$1" in check|build|test|run|bench|clippy|doc) echo "snapshot.sh: give only the arguments of cargo check (the snapshot's target directory is for cargo check only, 07 §4)" >&2; exit 2 ;; esac
snap=${SNAP_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/snap-records}
case "$snap" in "$root"/*) echo "snapshot.sh: the snapshot must live outside the repository ($snap)" >&2; exit 2 ;; esac
free=$(df --output=avail -BG "$root" | tail -1 | tr -dc 0-9)
if [ "$free" -lt 38 ]; then
  echo "snapshot.sh: only ${free} GB free on $root (keep at least 35 GB, 07 §3): not building" >&2
  exit 2
fi
tmp=$snap.extract.$$
mkdir -p "$tmp" "$snap"
trap 'rm -rf "$tmp"' EXIT
git -C "$root" archive "$rev" | tar -x -C "$tmp"
touched=0
lay() { # lay <source dir> [--delete]: copy what differs, touch it
  local changed f
  changed=$(rsync -r --links --perms --checksum "${@:2}" --out-format='%n' "$1/" "$snap/")
  while IFS= read -r f; do
    if [ -n "$f" ] && [ -f "$snap/$f" ]; then touch "$snap/$f"; touched=$((touched + 1)); fi
  done <<< "$changed"
}
lay "$tmp" --delete
rm -rf "$tmp"
[ -z "$over" ] || lay "$over"
echo "snapshot.sh: $(git -C "$root" rev-parse --short "$rev")${over:+ with $over} in $snap, $touched files touched; cargo check $*"
cd "$root"
nix develop "$root#interface" -c env CARGO_TARGET_DIR="$root/target/next-records-snap" CARGO_BUILD_JOBS=2 \
  RUSTC_WORKSPACE_WRAPPER="$root/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh" \
  "$root/.agents/reports/interface-architecture/tools/cargo-guarded.sh" records check --manifest-path "$snap/Cargo.toml" "$@"
