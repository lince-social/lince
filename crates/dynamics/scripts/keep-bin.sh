#!/usr/bin/env bash
# Keeps a measured binary with the tree it was built from (07-workstreams.md §4): copies <binary>
# to target/next-dynamics/bins/<name> and writes <name>.tree beside it — HEAD, `git status
# --porcelain`, a hash of `git diff`, and the crates that held uncommitted changes.
#
# Usage (from the repository root): crates/dynamics/scripts/keep-bin.sh <binary> <name>
# With SNAPSHOT=<rev>: the binary was built from a clean `git archive <rev>` snapshot (no
# uncommitted work of any workstream in it), and the tree file says so instead of the status.
set -euo pipefail
bin=${1:?usage: keep-bin.sh <binary> <name>}
name=${2:?usage: keep-bin.sh <binary> <name>}
root=$(git rev-parse --show-toplevel)
dir=$root/target/next-dynamics/bins
mkdir -p "$dir"
cp "$bin" "$dir/$name"
if [ -n "${SNAPSHOT:-}" ]; then
    {
        echo "binary: $bin"
        echo "kept: $(date -Iseconds)"
        echo "head: $(git -C "$root" rev-parse "$SNAPSHOT")"
        echo "built from a clean git archive snapshot of that commit: no uncommitted changes"
    } > "$dir/$name.tree"
    echo "kept $dir/$name (snapshot of $SNAPSHOT)"
    exit 0
fi
{
    echo "binary: $bin"
    echo "kept: $(date -Iseconds)"
    echo "head: $(git -C "$root" rev-parse HEAD)"
    echo "diff-sha256: $(git -C "$root" diff | sha256sum | cut -d' ' -f1)"
    echo "crates with uncommitted changes: $(git -C "$root" status --porcelain | awk '{print $2}' | grep -o '^crates/[^/]*' | sort -u | tr '\n' ' ')"
    echo "status:"
    git -C "$root" status --porcelain
} > "$dir/$name.tree"
echo "kept $dir/$name"
