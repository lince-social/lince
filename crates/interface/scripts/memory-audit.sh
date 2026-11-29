#!/usr/bin/env bash
# The memory audit of lince-interface (P-57): each session rests, then its workspace is left for an
# empty one and shown again (`window --switch`), with the whole audit at rest, 3 s after each switch
# and after a trim asked for at the end (`memory.audits` in each record), and the trims that follow
# Content's releases (P-58).
#
# Sessions ($SESSIONS, default "cards pictures program"):
#   cards     the 1,000-card relation view
#   pictures  the same with 100 pictures landed (`--images 100`; scripts/make-pictures.py wrote them)
#   program   the same with one program window (vkcube, the game stand-in) on the canvas
#
# Variants: each argument after the output directory is `<label>=<binary>` with optional window
# options after a comma, for example `notrim=target/next-runs/bin/lince-interface-fast-r11,--no-trim`;
# an option `NAME=VALUE` (an upper-case name) is set in that run's environment instead, for example
# `slab=<binary>,ANV_DEBUG=` (an empty `ANV_DEBUG`: the driver's defaults, render's DR-79 off).
# $RUNS runs of each (default 3), sessions and variants interleaved in each round, all in one hold
# of the measuring lock (07 §4: at most 20 minutes; split the variants over two calls if longer).
# Every run goes under the GPU hang watcher (window.sh); a hang stops the batch (exit 99).
#
# Run from the repository root inside the development shell:
#   nix develop .#interface -c crates/interface/scripts/memory-audit.sh <out-dir> <label>=<bin>[,opts] ...
# then scripts/memory-summary.py <out-dir>.
set -u
out=${1:?usage: memory-audit.sh <out-dir> <label>=<bin>[,options] ...}; shift
[ $# -gt 0 ] || { echo "memory-audit: no variants" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../../.." && pwd)
scripts=$(cd "$(dirname "$0")" && pwd)
tools=$root/.agents/reports/interface-architecture/tools
mkdir -p "$out"

vkcube=$(nix build --no-link --print-out-paths nixpkgs#vulkan-tools 2>/dev/null)/bin/vkcube
sessions=${SESSIONS:-cards pictures program}
if [ ! -x "$vkcube" ]; then
  echo "memory-audit: vkcube unavailable: the program session is skipped"
  sessions=${sessions//program/}
fi

"$tools/take-lock.sh" program "memory audit: $sessions × $# variants (pid $$)"
trap '"$tools/release-lock.sh" program' EXIT
if ! "$tools/wait-quiet.sh" program 10; then
  echo "the machine did not go quiet in 10 minutes: measuring anyway"
  { date -Iseconds; ps -eo pid,ni,pcpu,etime,args --sort=-pcpu | head -25; } > "$out/not-quiet.txt"
fi
echo "measuring from $(date +%T)"

data=${LINCE_INTERFACE_DATA:-${XDG_DATA_HOME:-$HOME/.local/share}/lince-interface/dev}
scene_copy=$out/scene-before
rm -rf "$scene_copy"; cp -a "$data/scene" "$scene_copy"
restore_scene() { rm -rf "$data/scene"; cp -a "$scene_copy" "$data/scene"; }

for rep in $(seq 1 "${RUNS:-3}"); do
  for session in $sessions; do
    case "$session" in
      cards) extra=(--switch) ;;
      pictures) extra=(--switch --images 100) ;;
      program) extra=(--switch --compositor --program "$vkcube --wsi wayland") ;;
      *) echo "memory-audit: unknown session $session" >&2; exit 2 ;;
    esac
    for spec in "$@"; do
      label=${spec%%=*}
      rest=${spec#*=}
      bin=${rest%%,*}
      opts=()
      [ "$rest" != "$bin" ] && IFS=, read -r -a opts <<< "${rest#*,}"
      envs=()
      args=()
      for o in "${opts[@]}"; do
        if [[ $o =~ ^[A-Z_][A-Z0-9_]*= ]]; then envs+=("$o"); else args+=("$o"); fi
      done
      name=$session-$label-$rep
      env "${envs[@]}" "$scripts/window.sh" "$bin" "$out/$name.json" -- "${extra[@]}" "${args[@]}"
      code=$?
      restore_scene
      if [ "$code" = 99 ]; then
        echo "GPU HANG during $name: the batch stops ($(date +%T))" | tee -a "$out/GPU-HANG"
        exit 99
      fi
      echo "$name: exit $code ($(date +%T))"
    done
  done
done
