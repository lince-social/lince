#!/usr/bin/env bash
# Game input end to end, nested (HANDOFF §7): a Niri of its own runs as a window inside the
# desktop's Niri; lince-interface runs inside that one; lock-probe runs inside lince-interface and takes the
# pointer at its first click. virtual-pointer moves the inner Niri's pointer (never the desktop's):
# onto the probe, a click, then a burst of relative motion. The probe releases its lock after a
# given number of relative motions, as a game opening its menu does; the rest of the burst must
# then move the cursor again.
#
# What it checks: the lock activates (pointer over the window, keyboard there after the click);
# every relative motion of the inner Niri reaches the probe; under the lock the probe gets no
# absolute motion (lince-interface locked the inner Niri's pointer, DS-39); after the release it does;
# the pointer leaving for the canvas is the probe's leave (DS-40); the probe's hidden cursor is
# hidden (no cursor pixels at the pointer in a capture of the inner output). With --confine, the
# probe confines instead: its motions stay inside its surface, with no leave until it releases.
#
# Under the lock (round 5, the Compositor's I-11): five clicks and five wheel steps between the
# bursts reach the probe with no absolute motion before them. With --mid-batch the probe asks
# for its lock at start; the click that gives it the keyboard comes in one write with 40
# relative motions and the release, so the lock activates in the middle of one batch of input
# and the rest of the batch must bring no absolute motion either.
#
# With --confine-mid-batch (round 6, the Compositor's I-11 for confinements) the probe asks at
# start for a confinement to the middle half of its surface; the click that gives it the
# keyboard comes in one write with 100 relative motions of (3, 1), which carry the pointer
# 300 px right, past the region's edge (225 px from the middle), before lince-interface hears of the
# confinement. Every motion while it holds must stay inside the region (the summary's
# held_outside: 0). The inner Niri's own pointer escaped meanwhile (lince-interface could not confine
# it in time, nested), so 100 motions back bring it into the region, where it is confined from
# then on; the clicks, the wheel and 200 more follow, and the probe lets go after 300.
#
# usage: lock-check.sh <out-dir> <lince-interface | --direct> [--confine | --mid-batch | --confine-mid-batch]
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

probe_args="--seconds 30 --release-after 100 --hide-cursor ${PROBE_EXTRA:-}"
[ "$mode" = "--confine" ] && probe_args="$probe_args --confine"
[ "$mode" = "--mid-batch" ] && probe_args="$probe_args --at-start"
[ "$mode" = "--confine-mid-batch" ] && probe_args="$probe_args --confine --at-start --release-after 300"
if [ "$next" = "--direct" ]; then
  # The baseline: the probe in the inner Niri itself.
  WAYLAND_DISPLAY=$inner "$bin/lock-probe" $probe_args > "$out/probe.jsonl" 2> "$out/probe.err" &
  next_pid=$!
  sleep 3
else
  # lince-interface inside it, with the probe as its program, on a copy of the harness's data.
  cp -r /tmp/lince-compositor-harness/next-data "$work/next-data"
  WAYLAND_DISPLAY=$inner "$next" --data "$work/next-data" window --compositor --no-access --size 1280x800 \
    --seconds 34 --no-script --record "$out/next.json" --program "$bin/lock-probe $probe_args > $out/probe.jsonl 2> $out/probe.err" \
    > "$out/next.out" 2> "$out/next.err" &
  next_pid=$!
  sleep 8
fi

# The pointer onto the middle of the inner output (lince-interface's window, the probe at its centre),
# a click, 200 relative motions of (3, 1) at 500 Hz, then to a corner of the output (the canvas):
# the probe hears the pointer leave. The inner output is captured with its cursor before the
# click (the default arrow over the probe) and while the probe holds the pointer with its cursor
# hidden.
vp() { WAYLAND_DISPLAY=$inner "$bin/virtual-pointer" "$@" >> "$out/pointer.jsonl" 2>> "$out/pointer.err"; }
shot() { WAYLAND_DISPLAY=$inner grim -t ppm -c "$out/$1.ppm" 2>> "$out/grim.err"; }
# The probe must have the pointer before the click, and lince-interface's elements pinned to the screen
# may cover parts of its window: try points from the middle outwards until the probe's last
# pointer event is an enter that holds for 300 ms.
holds() { [ "$(grep -o '"event":"\(enter\|leave\)"' "$out/probe.jsonl" 2>/dev/null | tail -1)" = '"event":"enter"' ]; }
found=
for p in "500 500" "450 450" "550 550" "400 500" "600 500" "500 400" "500 600" "350 350" "650 650" \
         "350 650" "650 350" "300 500" "700 500" "500 300" "500 700" "250 250" "750 750" "250 750" "750 250"; do
  set -- $p
  vp abs "$1" "$2" 1000 1000 wait 150 rel 1 0 wait 300
  if holds; then found="$1 $2"; break; fi
done
[ -n "$found" ] && echo "the probe has the pointer at $found of 1000" >> "$out/notes.txt" || echo "the probe never had the pointer" >> "$out/notes.txt"
shot before-click
if [ "$mode" = "--mid-batch" ]; then
  vp click-burst 40 3 1 wait 500
  shot held
  # 40 relative motions held so far: 30 more, the clicks and the wheel, then the rest; the probe
  # lets go at 100 held, and the remaining 100 move the cursor again.
  vp burst 30 3 1 500 clicks 5 10 wheel 5 10 burst 130 3 1 500 wait 500
elif [ "$mode" = "--confine-mid-batch" ]; then
  vp click-burst 100 3 1 wait 500
  shot held
  # 100 held so far: 100 back, the clicks and the wheel, then 200 more; the probe lets go at 300
  # held, and the remaining 100 move the cursor again.
  vp burst 100 -3 -1 500 clicks 5 10 wheel 5 10 burst 200 3 1 500 wait 500
else
  vp click wait 500
  shot held
  vp burst 30 3 1 500 clicks 5 10 burst 30 3 1 500 wheel 5 10 burst 140 3 1 500 wait 500
fi
vp abs 20 20 1000 1000 wait 500
shot left
wait "$next_pid"
at=$(echo "${found:-500 500}" | tr ' ' ',')
python3 "$root/crates/compositor/scripts/cursor-crop.py" --at "$at" "$out/before-click.ppm" "$out/held.ppm" > "$out/cursor.json" 2>&1
tail -1 "$out/probe.jsonl"
cat "$out/cursor.json"
