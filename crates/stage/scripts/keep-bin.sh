#!/usr/bin/env bash
# Keeps a measured binary with the tree it was built from (07-workstreams.md §4): copies <binary>
# to target/next-render/bins/<name> and writes <name>.tree beside it — HEAD, `git status
# --porcelain`, a hash of `git diff`, and the crates that held uncommitted changes.
#
# Usage (from the repository root): crates/stage/scripts/keep-bin.sh <binary> <name>
set -euo pipefail
bin=${1:?usage: keep-bin.sh <binary> <name>}
name=${2:?usage: keep-bin.sh <binary> <name>}
root=$(git rev-parse --show-toplevel)
dir=$root/target/next-render/bins
mkdir -p "$dir"
cp "$bin" "$dir/$name"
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
