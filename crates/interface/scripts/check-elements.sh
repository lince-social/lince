#!/usr/bin/env bash
# The default elements across restarts (P-31), in windows inside Niri, under the measuring lock
# (07-workstreams.md §4). Four runs of `lince-interface window --no-script` on the development scene,
# kept between them:
#
#   1. --elements: the workspace is seeded (once), the elements are pinned from the first frame;
#      the toolbar, revealed by hovering the corner mark, is carried 240 px right and 160 px up by
#      the Stage's move, which saves its pin;
#   2. --elements: the toolbar is restored where run 1 left it, then carried back;
#   3. --elements-remove: the toolbar is restored at its default place, then removed by the user's
#      path (edit mode on through its Edit toggle, selected by a press on its body between its
#      controls — EDIT_BODY, stage DS-38 —, Delete, the deletion dialog's Delete, edit mode off);
#   4. the toolbar stays removed; the corner mark and the rest are where they were.
#
# The development scene is put back as it was after run 2 (seeded, the toolbar at its default).
#
# Each run's record has `elements.at_start` (every element's box, and whether each pinned one is
# where its saved pin puts it) and `startup.elements_live_ms`. Prints a summary.
#
# usage: check-elements.sh <path to lince-interface> <output dir>
set -u
bin=$1; out=$2
root=$(cd "$(dirname "$0")/../../.." && pwd)
scripts=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"

"$root/.agents/reports/interface-architecture/tools/take-lock.sh" program "default elements across restarts (pid $$)"
trap '"$root/.agents/reports/interface-architecture/tools/release-lock.sh" program' EXIT
if ! "$root/.agents/reports/interface-architecture/tools/wait-quiet.sh" program 10; then
  echo "the machine did not go quiet in 10 minutes: running anyway"
  { date -Iseconds; ps -eo pid,ni,pcpu,etime,args --sort=-pcpu | head -25; } > "$out/not-quiet.txt"
fi

data=${LINCE_INTERFACE_DATA:-${XDG_DATA_HOME:-$HOME/.local/share}/lince-interface/dev}
"$scripts/window.sh" "$bin" "$out/1-move.json" -- --no-script --elements || { [ $? = 99 ] && { echo "GPU HANG: the check stops ($(date +%T))" | tee -a "$out/GPU-HANG"; exit 99; }; }
"$scripts/window.sh" "$bin" "$out/2-restored-move-back.json" -- --no-script --elements || { [ $? = 99 ] && { echo "GPU HANG: the check stops ($(date +%T))" | tee -a "$out/GPU-HANG"; exit 99; }; }
rm -rf "$out/scene-after-2"; cp -a "$data/scene" "$out/scene-after-2"
"$scripts/window.sh" "$bin" "$out/3-restored-remove.json" -- --no-script --elements-remove || { [ $? = 99 ] && { echo "GPU HANG: the check stops ($(date +%T))" | tee -a "$out/GPU-HANG"; exit 99; }; }
"$scripts/window.sh" "$bin" "$out/4-stays-removed.json" -- --no-script || { [ $? = 99 ] && { echo "GPU HANG: the check stops ($(date +%T))" | tee -a "$out/GPU-HANG"; exit 99; }; }
rm -rf "$data/scene"; cp -a "$out/scene-after-2" "$data/scene"
"$root/.agents/reports/interface-architecture/tools/release-lock.sh" program; trap - EXIT

python3 - "$out" <<'EOF'
import json, os, sys
out = sys.argv[1]
for name in ("1-move", "2-restored-move-back", "3-restored-remove", "4-stays-removed"):
    try:
        r = json.load(open(os.path.join(out, name + ".json")))
    except Exception as e:
        print(f"{name}: no record ({e})"); continue
    e = r.get("elements") or {}
    s = r.get("startup") or {}
    at = e.get("at_start") or {}
    corner = next((x for x in at.get("list", []) if x.get("kind") == "workspace.toolbar"), {})
    kinds = [x.get("kind", "").replace("workspace.", "") for x in at.get("list", [])]
    print(f"{name}: seeded now {e.get('seeded_now')}, {e.get('saved')} saved; live at {s.get('elements_live_ms')} ms "
          f"(first frame {s.get('first_frame_ms')}, first presented {s.get('first_presented_ms')}, Content started {s.get('content_started_ms')}, "
          f"Cell open {s.get('cell_open_ms')}; output {at.get('output')}); toolbar at {corner.get('centre')}, "
          f"saved pin puts it at {corner.get('pinned_at')}; every pinned element as saved: {at.get('pinned_as_saved')}; "
          f"moved: {e.get('moved')}; removed: {e.get('removed')}; elements: {kinds}; void phases: {r.get('void_phases')}")
EOF
