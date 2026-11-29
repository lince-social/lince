#!/usr/bin/env bash
# Builds a measured binary from a clean snapshot of a commit (07-workstreams.md §4: no other
# workstream's uncommitted work gets in) into target/next-world, and keeps it with the tree it came
# from: target/next-world/bins/<name> and <name>.tree beside it.
#
# The snapshot is a source tree, so it lives outside target/ (AGENTS.md), in SNAP_DIR (default:
# this session's /home/user/.claude/jobs/c9fcd6a7/tmp/snap-world), refreshed by content (rsync
# --checksum): only files that changed get a new time, so cargo rebuilds only what changed. Cargo
# runs from the repository inside its development shell (the flake is never read from the
# snapshot), through the shared build guard, with --manifest-path pointing at the snapshot.
#
# Run from the repository root, outside the development shell:
#   crates/world/scripts/snapshot.sh <rev> <name> <cargo subcommand and arguments...>
# e.g. TARGET=spatial_records_null crates/world/scripts/snapshot.sh HEAD records-room test --release -p lince-stage --test spatial_records_null --no-run
# (TARGET names the executable to keep when the command builds several: a test also builds its
# package's bins.)
#      crates/world/scripts/snapshot.sh HEAD lince-interface-room build -p lince-interface --profile fast
set -euo pipefail
root=$(git rev-parse --show-toplevel)
rev=$(git -C "$root" rev-parse --verify "${1:?usage: snapshot.sh <rev> <name> <cargo arguments...>}^{commit}")
name=${2:?usage: snapshot.sh <rev> <name> <cargo arguments...>}
shift 2
snap=${SNAP_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/snap-world}
case "$snap" in "$root"/*) echo "snapshot: the snapshot must live outside the repository ($snap)" >&2; exit 2 ;; esac
free=$(df --output=avail -BG "$root" | tail -1 | tr -dc 0-9)
if [ "$free" -lt 40 ]; then
  echo "snapshot: only ${free} GB free on $root (keep at least 35 GB, 07 §3): not building" >&2
  exit 2
fi
tmp=$snap.extract.$$
mkdir -p "$tmp" "$snap"
trap 'rm -rf "$tmp"' EXIT
git -C "$root" archive "$rev" | tar -x -C "$tmp"
# OVERLAY="<paths…>": these files of the working tree replace the commit's (the 3D workstream's own
# uncommitted change under test, nothing else); each is listed in the tree file with its hash.
for f in ${OVERLAY:-}; do
  mkdir -p "$tmp/$(dirname "$f")"
  cp "$root/$f" "$tmp/$f"
done
rsync -r --links --perms --checksum --delete "$tmp/" "$snap/"
rm -rf "$tmp"
log=$(mktemp)
cd "$root"
nix develop "$root#interface" -c env CARGO_TARGET_DIR="$root/target/next-world" CARGO_BUILD_JOBS=2 \
  RUSTC_WORKSPACE_WRAPPER="$root/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh" \
  "$root/.agents/reports/interface-architecture/tools/cargo-guarded.sh" world "$@" --manifest-path "$snap/Cargo.toml" \
  --message-format=json-render-diagnostics > "$log"
# The executable of target TARGET (a test's or a bin's name), or the last one built.
bin=$(python3 -c '
import json, sys
want, exe = sys.argv[2], None
for line in open(sys.argv[1]):
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if m.get("reason") == "compiler-artifact" and m.get("executable"):
        if not want or m.get("target", {}).get("name") == want:
            exe = m["executable"]
print(exe or "")
' "$log" "${TARGET:-}")
[ -n "$bin" ] || { echo "snapshot: no executable in the build's output ($log)" >&2; exit 1; }
mkdir -p "$root/target/next-world/bins"
cp "$bin" "$root/target/next-world/bins/$name"
{
  echo "binary: $bin"
  echo "kept: $(date -Iseconds)"
  echo "head: $rev"
  if [ -n "${OVERLAY:-}" ]; then
    echo "built from a git archive snapshot of that commit with these working-tree files over it ($*):"
    for f in $OVERLAY; do echo "  $f $(sha256sum "$root/$f" | cut -c1-16)"; done
  else
    echo "built from a clean git archive snapshot of that commit: no uncommitted changes ($*)"
  fi
} > "$root/target/next-world/bins/$name.tree"
rm -f "$log"
echo "kept target/next-world/bins/$name (snapshot of $rev)"
