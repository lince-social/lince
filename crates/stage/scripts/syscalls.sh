#!/usr/bin/env bash
# System calls per program frame (render's DR-60): a `program` run under `strace -f -Y` twice, 4 s
# and 14 s, with the kernel-log hang watcher armed (render's GPU safety rule), then syscalls.py on
# the difference. strace slows every call, so these runs give counts, never times; run them
# through tools/run-guarded.sh, not under the measuring lock.
#
# usage (from the repository root, inside the development shell):
#   crates/stage/scripts/syscalls.sh <stage-proof> <out dir> <name> headless|nested [stage-proof options…]
# Environment switches (LINCE_STAGE_FENCE_WATCH=sync-file, …) pass through to the proof.
set -u
bin=$1; out=$2; name=$3; host=$4; shift 4
root=$(pwd)
mkdir -p "$out"
for secs in 4 14; do
  pre=$out/$name-$secs
  : > "$pre.hang"
  ( journalctl -k -f -n 0 --no-pager 2>/dev/null | grep --line-buffered -m1 -i 'gpu hang' > "$pre.hang"; pkill -f "$bin" ) & watcher=$!
  sleep 1
  if [ "$host" = nested ]; then
    # run-nested.sh starts the binary it is given: a wrapper puts strace in front of the proof.
    wrap=$out/$name-$secs.wrap.sh
    printf '#!/usr/bin/env bash\nexec strace -f -Y -qq -o %q %q "$@"\n' "$pre.strace" "$bin" > "$wrap"
    chmod +x "$wrap"
    timeout 300 "$root/crates/stage/scripts/run-nested.sh" "$wrap" "$pre.json" program --seconds "$secs" "$@"
  else
    timeout 300 strace -f -Y -qq -o "$pre.strace" "$bin" program --seconds "$secs" "$@" > "$pre.json" 2> "$pre.err"
  fi
  echo "$name-$secs: exit $?"
  pkill -P $watcher 2>/dev/null; kill $watcher 2>/dev/null
  if [ -s "$pre.hang" ]; then echo "GPU HANG: $(cat "$pre.hang")"; exit 1; fi
done
python3 "$root/crates/stage/scripts/syscalls.py" "$out/$name-4.strace" "$out/$name-4.json" "$out/$name-14.strace" "$out/$name-14.json" stage | tee "$out/$name.txt"
