#!/usr/bin/env bash
# Game input end to end, nested (HANDOFF §7): a Niri of its own runs as a window inside the
# desktop's Niri; lince-next runs inside that one; lock-probe runs inside lince-next and takes the
# pointer at its first click. virtual-pointer moves the inner Niri's pointer (never the desktop's):
# onto the probe, a click, then a burst of relative motion. The probe releases its lock after a
# given number of relative motions, as a game opening its menu does; the rest of the burst must
# then move the cursor again.
#
# What it checks: the lock activates (pointer over the window, keyboard there after the click);
# every relative motion of the inner Niri reaches the probe; under the lock the probe gets no
# absolute motion (lince-next locked the inner Niri's pointer, DS-39); after the release it does.
#
# usage: lock-check.sh <out-dir> <lince-next | --direct> [--confine]
# --direct runs the probe in the inner Niri itself: the baseline, the same program under Niri.
# Needs, built with --features demo: target/next-compositor/fast/{lock-probe,virtual-pointer}.
set -u
out=$1; next=$2; shift 2
mode=${1:-}
root=/home/user/git/lince-social/lince
bin=$root/target/next-compositor/fast
mkdir -p "$out"
work=$(mktemp -d /tmp/lince-compositor-lock.XXXXXX)
trap 'kill $niri_pid 2>/dev/null; wait 2>/dev/null; rm -rf "$work"' EXIT

# The inner Niri: one output (its window), no animations, the window it hosts fills it; it
# writes its socket name where this script can read it.
cat > "$work/niri.kdl" <<EOF
layout {
    gaps 0
    default-column-width { proportion 1.0; }
    focus-ring { off; }
    border { off; }
}
animations { off; }
hotkey-overlay { skip-at-startup; }
prefer-no-csd
xwayland-satellite { off; }
spawn-at-startup "sh" "-c" "echo \$WAYLAND_DISPLAY > $work/socket"
EOF
WAYLAND_DISPLAY=${WAYLAND_DISPLAY_FOR_STAGE:-wayland-1} niri -c "$work/niri.kdl" > "$out/niri.log" 2>&1 &
niri_pid=$!
for _ in $(seq 1 100); do [ -s "$work/socket" ] && break; sleep 0.1; done
inner=$(cat "$work/socket" 2>/dev/null)
[ -n "$inner" ] || { echo "the inner Niri did not start" >&2; exit 1; }
echo "inner Niri: $inner" > "$out/notes.txt"
# Shown by the desktop's Niri, so frames flow (as run-nested.sh does): its window by pid.
outer=$(ls "${XDG_RUNTIME_DIR:-/run/user/1000}"/niri."${WAYLAND_DISPLAY_FOR_STAGE:-wayland-1}".*.sock 2>/dev/null | head -1)
if [ -n "$outer" ]; then
  id=$(NIRI_SOCKET=$outer niri msg --json windows 2>/dev/null | python3 -c "
import json, sys
print(next((w['id'] for w in json.load(sys.stdin) if w.get('pid') == $niri_pid), ''))")
  [ -n "$id" ] && NIRI_SOCKET=$outer niri msg action focus-window --id "$id" >/dev/null 2>&1
fi

probe_args="--seconds 22 --release-after 100"
[ "$mode" = "--confine" ] && probe_args="$probe_args --confine"
if [ "$next" = "--direct" ]; then
  # The baseline: the probe in the inner Niri itself.
  WAYLAND_DISPLAY=$inner "$bin/lock-probe" $probe_args > "$out/probe.jsonl" 2> "$out/probe.err" &
  next_pid=$!
  sleep 3
else
  # lince-next inside it, with the probe as its program, on a copy of the harness's data.
  cp -r /tmp/lince-compositor-harness/next-data "$work/next-data"
  WAYLAND_DISPLAY=$inner "$next" --data "$work/next-data" window --compositor --no-access --size 1280x800 \
    --seconds 26 --no-script --record "$out/next.json" --program "$bin/lock-probe $probe_args > $out/probe.jsonl 2> $out/probe.err" \
    > "$out/next.out" 2> "$out/next.err" &
  next_pid=$!
  sleep 6
fi

# The pointer onto the middle of the inner output (lince-next's window, the probe at its centre),
# a click, then 200 relative motions of (3, 1) at 500 Hz.
WAYLAND_DISPLAY=$inner "$bin/virtual-pointer" abs 500 500 1000 1000 wait 300 rel 2 0 wait 300 click wait 500 \
  burst 200 3 1 500 wait 500 > "$out/pointer.jsonl" 2> "$out/pointer.err"
wait "$next_pid"
tail -1 "$out/probe.jsonl"
