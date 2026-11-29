#!/usr/bin/env bash
# Every variant of the nested game-input check (HANDOFF §4): the probe under the inner Niri
# itself (--direct, the baseline) and inside lince-interface, with the lock taken at the first click,
# a lock taken in the middle of one batch (--mid-batch), a confinement (--confine) and a
# confinement taken in the middle of one batch that carries the pointer past its edge
# (--confine-mid-batch, round 6). Each run
# goes through run-guarded.sh (it waits for another workstream's measuring lock) and the
# kernel-log hang watcher (lince-interface draws on the real GPU). Run inside nix develop .#interface.
#
# usage: lock-check-all.sh <out-dir> <lince-interface>
set -u
out=$1; next=$2
root=/home/user/git/lince-social/lince
G=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"
{ date -Iseconds; uptime; sensors 2>/dev/null | grep -E "Package|Tctl" | head -2; } > "$out/ambient.txt"
for v in "direct --direct -" "next $next -" "direct-mid --direct --mid-batch" "next-mid $next --mid-batch" "next-confine $next --confine" \
         "direct-confine-mid --direct --confine-mid-batch" "next-confine-mid $next --confine-mid-batch"; do
  set -- $v
  name=$1; target=$2; mode=$3; [ "$mode" = - ] && mode=
  echo "== $name $(date +%T)"
  "$G/run-guarded.sh" compositor "$G/hang-watch.sh" "$root/crates/compositor/scripts/lock-check.sh" "$out/$name" "$target" $mode > "$out/$name.log" 2>&1
  echo "exit $?"
  grep '"summary"' "$out/$name/probe.jsonl" 2>/dev/null | tail -1
done
