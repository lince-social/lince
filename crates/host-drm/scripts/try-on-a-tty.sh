#!/usr/bin/env bash
# The display-plane host on the real displays (crates/host-drm/TRY-ON-A-TTY.md).
#
#   try-on-a-tty.sh build      from the desktop: builds drm-check and drm-probe (optimised)
#   try-on-a-tty.sh probe      anywhere: reads the KMS device without DRM master (safe in a session)
#   try-on-a-tty.sh run [N]    on a free virtual terminal: the check for N seconds (default 60)
#
# The check refuses to run inside a desktop session. While it runs: Escape or Ctrl+Alt+Backspace
# ends it, Ctrl+Alt+F1…F12 switch terminals, and it ends by itself after N seconds.
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
target="$repo/target/next-seat"
guard="$repo/.agents/reports/interface-architecture/tools/cargo-guarded.sh"
bin="$target/fast"

case "${1:-}" in
build)
    cd "$repo"
    nix develop .#interface -c env CARGO_TARGET_DIR="$target" CARGO_BUILD_JOBS=2 \
        "$guard" seat build --profile fast -p lince-host-drm --bins
    echo "built: $bin/drm-check and $bin/drm-probe"
    ;;
probe)
    cd "$repo"
    [ -x "$bin/drm-probe" ] || { echo "run '$0 build' first" >&2; exit 1; }
    out="$target/probe-$(date +%Y%m%d-%H%M%S).json"
    nix develop .#interface -c "$bin/drm-probe" --json "$out"
    echo "snapshot: $out"
    ;;
run)
    cd "$repo"
    [ -x "$bin/drm-check" ] || { echo "run '$0 build' first (from the desktop)" >&2; exit 1; }
    if [ -n "${WAYLAND_DISPLAY:-}" ] || [ -n "${DISPLAY:-}" ]; then
        echo "a desktop session runs here: switch to a free virtual terminal (Ctrl+Alt+F3), log in, and run this again" >&2
        exit 2
    fi
    case "$(tty)" in
    /dev/tty[0-9]*) ;;
    *) echo "not on a virtual terminal ($(tty)): switch to one (Ctrl+Alt+F3) and log in there" >&2; exit 2 ;;
    esac
    seconds="${2:-60}"
    log="$target/drm-check-$(date +%Y%m%d-%H%M%S).log"
    echo "drm-check for $seconds s; Escape ends it; the log goes to $log"
    sleep 2
    status=0
    nix develop .#interface -c env RUST_BACKTRACE=1 "$bin/drm-check" --seconds "$seconds" --log "$log" || status=$?
    echo
    echo "exit status $status; the summary:"
    grep -E "output [0-9]+:|stats|failed|error|refuse" "$log" || true
    echo "the whole log: $log"
    ;;
*)
    sed -n '2,10p' "$0"
    exit 2
    ;;
esac
