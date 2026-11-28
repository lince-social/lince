#!/usr/bin/env bash
# Commits the Records workstream's work onto HEAD through a private index (07-workstreams.md §5):
# the shared index's other entries and the working tree stay untouched, and the commit is refused
# if HEAD moved while it was made.
#
#   commit.sh <message file> [--hunks <path>=<regex>]... [--patch <diff>]... -- <own path>...
#
# - An **own path** is taken whole from the working tree (one that is gone there is removed).
# - A **shared file** — one that may hold other workstreams' uncommitted hunks — is never taken
#   whole. `--hunks <path>=<regex>` takes, from the working tree's diff against HEAD without
#   context lines, only the hunks in which a changed line matches the extended regex (the Records'
#   lines carry a `records` note in their comments), and applies them to HEAD's version;
#   `--patch <diff>` applies a diff against HEAD prepared by hand. What was taken is printed: read
#   it line by line.
# - The message file ends with the `Co-Authored-By:` line of the harness that runs the agent.
# - `DRY=1` commits nothing: it writes the touched files as the commit would hold them into a
#   directory and prints it as its last line, to lay over a snapshot and check the commit's own
#   tree first (`snapshot.sh <rev> --over <dir> ...`).
# - `SRC=<dir>` takes the own paths from that directory instead of the working tree: a commit of
#   the files a DRY run wrote and a snapshot checked, after the tree has moved on.
#
# Afterwards the shared index's entries of the touched paths follow the new HEAD.
set -euo pipefail
root=$(git rev-parse --show-toplevel)
cd "$root"
usage="usage: commit.sh <message file> [--hunks <path>=<regex>]... [--patch <diff>]... -- <own path>..."
msg=${1:?$usage}
shift
hunks=()
patches=()
while [ $# -gt 0 ] && [ "$1" != "--" ]; do
  case "$1" in
    --hunks) hunks+=("${2:?$usage}"); shift 2 ;;
    --patch) patches+=("${2:?$usage}"); shift 2 ;;
    *) echo "$usage" >&2; exit 2 ;;
  esac
done
[ "${1:-}" = "--" ] && shift
[ -f "$msg" ] || { echo "commit.sh: no message file $msg" >&2; exit 2; }
tail -n 1 "$msg" | grep -q '^Co-Authored-By: ' || { echo "commit.sh: the message must end with the Co-Authored-By line (07 §5)" >&2; exit 2; }
tmp=$(mktemp -d "${TMPDIR:-/tmp}/records-commit.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
old=$(git rev-parse HEAD)
branch=$(git symbolic-ref HEAD)
export GIT_INDEX_FILE=$tmp/index
git read-tree "$old"
touched=()

n=0
for spec in "${hunks[@]}"; do
  path=${spec%%=*}
  pattern=${spec#*=}
  n=$((n + 1))
  git diff -U0 "$old" -- "$path" > "$tmp/all-$n.diff"
  python3 - "$pattern" "$tmp/all-$n.diff" > "$tmp/mine-$n.diff" <<'PY'
import re, sys
pattern, lines = re.compile(sys.argv[1]), open(sys.argv[2]).read().split("\n")
head, hunks, cur = [], [], None
for line in lines:
    if line.startswith("@@"):
        cur = [line]
        hunks.append(cur)
    elif cur is None:
        head.append(line)
    elif line != "":
        cur.append(line)
kept = [h for h in hunks if any(l[:1] in "+-" and pattern.search(l[1:]) for l in h[1:])]
# A kept hunk's place in the new file counts only the kept hunks before it: the headers carry the
# working tree's line numbers, which the hunks left out have moved (git apply places a hunk
# without context by them: a pure insertion landed lines away, 28 November).
delta = 0
for h in kept:
    m = re.match(r"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)", h[0])
    a, b, d = int(m.group(1)), int(m.group(2) or 1), int(m.group(4) or 1)
    start = a + delta + (1 if b == 0 else 0)
    h[0] = "@@ -%d,%d +%d,%d @@%s" % (a, b, start if d else start - 1, d, m.group(5))
    delta += d - b
if kept:
    out = head + [l for h in kept for l in h]
    while out and out[-1] == "":
        out.pop()
    print("\n".join(out))
PY
  if [ ! -s "$tmp/mine-$n.diff" ]; then
    echo "commit.sh: no hunk of $path matches /$pattern/" >&2
    exit 2
  fi
  echo "--- hunks of $path matching /$pattern/ ($(grep -c '^@@' "$tmp/mine-$n.diff") of $(grep -c '^@@' "$tmp/all-$n.diff")):"
  grep -v '^diff --git\|^index \|^--- \|^+++ ' "$tmp/mine-$n.diff"
  git apply --cached --unidiff-zero "$tmp/mine-$n.diff"
  touched+=("$path")
done
for patch in "${patches[@]}"; do
  git apply --cached "$patch"
  while IFS= read -r path; do touched+=("$path"); done < <(git apply --numstat "$patch" | cut -f3)
done
src=${SRC:-.}
for path in "$@"; do
  if [ -e "$src/$path" ]; then
    blob=$(git hash-object -w --path "$path" -- "$src/$path")
    mode=$(git ls-tree "$old" -- "$path" | awk '{print $1}')
    if [ -z "$mode" ]; then
      if [ -x "$src/$path" ]; then mode=100755; else mode=100644; fi
    fi
    git update-index --add --cacheinfo "$mode,$blob,$path"
  else
    git update-index --force-remove -- "$path"
  fi
  touched+=("$path")
done
[ ${#touched[@]} -gt 0 ] || { echo "commit.sh: nothing to commit" >&2; exit 2; }
echo "--- staged against $(git rev-parse --short "$old"):"
git diff --cached --stat "$old"
if git diff --cached --quiet "$old"; then
  echo "commit.sh: no change against HEAD" >&2
  exit 2
fi

if [ "${DRY:-0}" = 1 ]; then
  dir=$(mktemp -d "${TMPDIR:-/tmp}/records-dry.XXXXXX")
  for path in "${touched[@]}"; do
    if git ls-files --error-unmatch -- "$path" >/dev/null 2>&1; then
      git checkout-index --prefix="$dir/" -- "$path"
    fi
  done
  echo "$dir"
  exit 0
fi

tree=$(git write-tree)
new=$(git commit-tree "$tree" -p "$old" -F "$msg")
git update-ref "$branch" "$new" "$old"
unset GIT_INDEX_FILE
# The shared index's entries of the touched paths follow the new HEAD.
for path in "${touched[@]}"; do
  line=$(git ls-tree "$new" -- "$path")
  if [ -n "$line" ]; then
    mode=$(printf '%s' "$line" | awk '{print $1}')
    blob=$(printf '%s' "$line" | awk '{print $3}')
    git update-index --add --cacheinfo "$mode,$blob,$path"
  else
    git update-index --force-remove -- "$path" 2>/dev/null || true
  fi
done
git show --stat --format='%h %s' HEAD | cut -c1-200 | head -40
