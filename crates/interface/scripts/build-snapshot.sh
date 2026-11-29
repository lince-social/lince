#!/usr/bin/env bash
# Builds a measured lince-interface from a clean snapshot of a commit (07-workstreams.md §4: no other
# workstream's uncommitted work gets in), with build-measure.sh's settings, and keeps it with the
# tree it was built from: target/next-runs/bin/lince-interface-<name> and <name>.tree.txt beside it.
#
# The snapshot is a source tree, so it lives outside target/ (AGENTS.md: target/ holds build
# outputs and test results only), in SNAP_DIR (default: the coordinator's temporary directory for
# this session, on the same disk). A new commit's tree is copied over the previous one by content
# (rsync --checksum, without keeping times): only files that changed get a new time, so cargo
# rebuilds what changed and nothing else, and never takes a stale artifact for a fresh one (a file
# of the new commit always ends up newer than anything built before it was copied).
#
# Cargo runs from the repository, inside its development shell (the flake is never read from the
# snapshot), and builds the snapshot's workspace through --manifest-path, into the Program's
# snapshot target directory (target/next-program-snap, 07 §4: never the shared tree's, where cargo
# would take one tree's crate for the other's), with the same configuration as the tree's builds.
#
# Run from the repository root, outside the development shell (it enters it):
#   crates/interface/scripts/build-snapshot.sh <rev> <name> [cargo options...]   (default: --profile fast)
set -euo pipefail
root=$(git rev-parse --show-toplevel)
rev=$(git -C "$root" rev-parse --verify "${1:?usage: build-snapshot.sh <rev> <name> [cargo options...]}^{commit}")
name=${2:?usage: build-snapshot.sh <rev> <name> [cargo options...]}
shift 2
[ $# -gt 0 ] || set -- --profile fast
snap=${SNAP_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/snap-program}
case "$snap" in "$root"/*) echo "build-snapshot: the snapshot must live outside the repository ($snap)" >&2; exit 2 ;; esac
tmp=$snap.extract.$$
free=$(df --output=avail -BG "$root" | tail -1 | tr -dc 0-9)
if [ "$free" -lt 40 ]; then
  echo "build-snapshot: only ${free} GB free on $root (keep at least 35 GB, 07 §3): not building" >&2
  exit 2
fi
mkdir -p "$tmp" "$snap"
trap 'rm -rf "$tmp"' EXIT
git -C "$root" archive "$rev" | tar -x -C "$tmp"
rsync -r --links --perms --checksum --delete "$tmp/" "$snap/"
rm -rf "$tmp"
profile=debug
prev=
for a in "$@"; do [ "$prev" = --profile ] && profile=$a; prev=$a; done
[ "$profile" = dev ] && profile=debug
echo "build-snapshot: $rev in $snap ($*), started $(date +%T)"
cd "$root"
nix develop "$root#interface" -c env SNAPSHOT="$rev" "$root/crates/interface/scripts/build-measure.sh" build --manifest-path "$snap/Cargo.toml" "$@"
out=$root/target/next-program-snap/$profile
mkdir -p "$root/target/next-runs/bin"
cp "$out/lince-interface" "$root/target/next-runs/bin/lince-interface-$name"
{
  cat "$out/lince-interface.tree.txt"
  echo "finished $(date -Iseconds)"
  echo "cargo options: $*"
} > "$root/target/next-runs/bin/lince-interface-$name.tree.txt"
echo "build-snapshot: kept target/next-runs/bin/lince-interface-$name ($(date +%T))"
