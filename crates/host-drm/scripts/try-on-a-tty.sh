#!/usr/bin/env bash
# The display-plane host on the real displays (crates/host-drm/TRY-ON-A-TTY.md).
#
#   try-on-a-tty.sh build      from the desktop: builds drm-check and drm-probe (optimised)
#   try-on-a-tty.sh probe      anywhere: reads the KMS device without DRM master (safe in a session)
#   try-on-a-tty.sh run [N]    on a free virtual terminal: the check for N seconds (default 60)
#   try-on-a-tty.sh interface [N] [--priority] [-- window options...]
#                              on a free virtual terminal: the whole interface (lince-interface window
#                              --host drm) for N seconds (default 60), its programs' windows and
#                              Xwayland included, then a summary of its run record. --priority
#                              gives it CAP_SYS_NICE as the park module's wrapper does (sudo asks
#                              for your password once). LINCE_INTERFACE_BIN names the binary (default:
#                              target/next-backend/fast/lince-interface, built from the desktop with
#                              `nix develop .#interface -c crates/interface/scripts/build-measure.sh build --profile fast`).
#
# Both refuse to run inside a desktop session. While they run, Ctrl+Alt+F1…F12 switch terminals
# and they end by themselves after N seconds. In the check, Escape or Ctrl+Alt+Backspace ends it.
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
interface)
    cd "$repo"
    shift
    priority=0
    seconds=60
    extra=()
    while [ $# -gt 0 ]; do
        case "$1" in
        --priority) priority=1 ;;
        --) shift; extra=("$@"); break ;;
        *) seconds=$1 ;;
        esac
        shift
    done
    interface_bin="${LINCE_INTERFACE_BIN:-$repo/target/next-backend/fast/lince-interface}"
    [ -x "$interface_bin" ] || { echo "no lince-interface at $interface_bin: build it from the desktop (see '$0' without arguments), or name one with LINCE_INTERFACE_BIN" >&2; exit 1; }
    if [ -n "${WAYLAND_DISPLAY:-}" ] || [ -n "${DISPLAY:-}" ]; then
        echo "a desktop session runs here: switch to a free virtual terminal (Ctrl+Alt+F3), log in, and run this again" >&2
        exit 2
    fi
    case "$(tty)" in
    /dev/tty[0-9]*) ;;
    *) echo "not on a virtual terminal ($(tty)): switch to one (Ctrl+Alt+F3) and log in there" >&2; exit 2 ;;
    esac
    out="$target/interface-drm-$(date +%Y%m%d-%H%M%S)"
    if [ "$priority" = 1 ]; then
        echo "lince-interface on the displays for $seconds s, with CAP_SYS_NICE as the park module's wrapper gives it"
        sudo -v || exit 1
    else
        echo "lince-interface on the displays for $seconds s, without a grant"
    fi
    echo "its record: $out.json (standard error: $out.err)"
    sleep 2
    status=0
    nix develop .#interface -c bash "$0" interface-inner "$interface_bin" "$out" "$seconds" "$priority" "${extra[@]}" || status=$?
    echo
    echo "exit status $status (99: the GPU hang watcher stopped it)"
    if [ -f "$out.json" ]; then
        python3 -I - "$out.json" <<'SUMMARY'
import json, sys
r = json.load(open(sys.argv[1]))
p = r.get("priorities", {})
caps = p.get("capabilities", {})
threads = p.get("threads", {})
print(f"GPU queue priority: {p.get('queue_priority')}  (realtime or high: granted; medium or default: not)")
print(f"threads raised: {p.get('raised')}  base nice {p.get('base_nice')};  stage {threads.get('stage')}  content {threads.get('content')}")
workers = {n: threads[n] for n in ("upload", "images", "imports", "splats", "world-effects", "world-memory", "capture", "prep-late", "drm-display", "watchdog") if n in threads}
print(f"the Stage's workers (nice: count): {workers}")
print(f"CAP_SYS_NICE at start: {caps.get('sys_nice_at_start')}  passed on: {caps.get('passed_on')}  threads at the clear: {caps.get('threads_at_clear')}")
for c in p.get("children", []):
    print(f"  launched {c['name']} (pid {c['pid']}): nice {c['nice']}, holds no capability: {c['holds_none']}")
host = r.get("host") or {}
for o in host.get("outputs", []):
    s = o.get("stats", {})
    print(f"output {o.get('name')}: frames {s.get('frames')}, flips {s.get('flips')}, direct scan-out {s.get('direct_frames')}, with overlays {s.get('overlay_frames')}, overlays alone {s.get('overlay_only_frames')}, plane tests {s.get('plane_tests')}")
f = host.get("gpu_floor")
print(f"GPU floor: {f}" if f else "GPU floor: not read (no i915 or xe card)")
SUMMARY
    fi
    ;;
interface-inner)
    # Inside the development shell (its libraries): the run itself, under the GPU hang watcher.
    interface_bin=$2
    out=$3
    seconds=$4
    priority=$5
    shift 5
    hang="$repo/.agents/reports/interface-architecture/tools/hang-watch.sh"
    args=(window --host drm --no-script --seconds "$seconds" --compositor --xwayland --record "$out.json" "$@")
    if [ "$priority" = 1 ]; then
        # The NixOS wrapper's state: CAP_SYS_NICE permitted, effective, inheritable and ambient, as
        # this user, with this environment (sudo would drop it).
        mapfile -d '' vars < <(env -0)
        exec sudo "$(command -v setpriv)" --reuid="$(id -u)" --regid="$(id -g)" --init-groups \
            --inh-caps=+sys_nice --ambient-caps=+sys_nice -- env -i "${vars[@]}" "$hang" "$interface_bin" "${args[@]}" > "$out.stdout" 2> "$out.err"
    fi
    exec "$hang" "$interface_bin" "${args[@]}" > "$out.stdout" 2> "$out.err"
    ;;
*)
    sed -n '2,20p' "$0"
    exit 2
    ;;
esac
