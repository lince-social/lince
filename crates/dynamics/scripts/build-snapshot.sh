#!/usr/bin/env bash
# Builds measured dynamics binaries from a clean snapshot of a commit (07-workstreams.md §4: no
# other workstream's uncommitted work gets in) and keeps each with the tree it was built from:
# target/next-dynamics/bins/<name>-<binary> and its .tree beside it (keep-bin.sh).
#
# The snapshot is a source tree, so it lives outside target/ (AGENTS.md), in SNAP_DIR (default:
# this session's temporary directory). A new commit's tree is copied over the previous one by
# content (rsync --checksum), so cargo rebuilds only what changed. Cargo runs from the
# repository, inside its development shell and through the shared build guard, building the
# snapshot's workspace through --manifest-path into target/next-dynamics.
#
# Run from the repository root, outside the development shell:
#   crates/dynamics/scripts/build-snapshot.sh <rev> <name> [cargo options...]
#   (default: --release -p lince-dynamics --bins; add -p lince-dynamics-rooms for the product's
#   room, which builds the Stage too)
set -euo pipefail
root=$(git rev-parse --show-toplevel)
rev=$(git -C "$root" rev-parse --verify "${1:?usage: build-snapshot.sh <rev> <name> [cargo options...]}^{commit}")
name=${2:?usage: build-snapshot.sh <rev> <name> [cargo options...]}
shift 2
[ $# -gt 0 ] || set -- --release -p lince-dynamics --bins
snap=${SNAP_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/snap-dynamics}
case "$snap" in "$root"/*) echo "build-snapshot: the snapshot must live outside the repository ($snap)" >&2; exit 2 ;; esac
free=$(df --output=avail -BG "$root" | tail -1 | tr -dc 0-9)
if [ "$free" -lt 40 ]; then
  echo "build-snapshot: only ${free} GB free on $root (keep at least 35 GB, 07 §3): not building" >&2
  exit 2
fi
tmp=$snap.extract.$$
mkdir -p "$tmp" "$snap"
trap 'rm -rf "$tmp"' EXIT
git -C "$root" archive "$rev" | tar -x -C "$tmp"
rsync -r --links --perms --checksum --delete "$tmp/" "$snap/"
rm -rf "$tmp"
echo "build-snapshot: $rev in $snap ($*), started $(date +%T)"
cd "$root"
nix develop "$root#interface" -c env CARGO_TARGET_DIR="$root/target/next-dynamics" CARGO_BUILD_JOBS=2 \
  "$root/.agents/reports/interface-architecture/tools/cargo-guarded.sh" dynamics build --manifest-path "$snap/Cargo.toml" "$@"
for b in dynamics-h1 dynamics-view dynamics-spatial dynamics-rooms; do
  [ -e "$root/target/next-dynamics/release/$b" ] && SNAPSHOT="$rev" "$root/crates/dynamics/scripts/keep-bin.sh" "$root/target/next-dynamics/release/$b" "$name-$b"
done
echo "build-snapshot: done ($(date +%T))"
