#!/usr/bin/env bash
# The Cell at rest (crates/cell/tests/idle.rs), measured under the measuring lock
# (07-workstreams.md §4): wake-ups and CPU by thread and the statements run, on a copy of the
# development Cell (never the owner's data), round robin over the variants given, three runs each.
#
# usage (from the repository root, inside the development shell):
#   crates/cell/scripts/measure-idle.sh <out-dir> <variant>...
# A variant is NAME=BINARY[:ENV=VALUE,...], for example
#   after=target/next-backend/measure/bin/idle-gated
#   no-mdns=target/next-backend/measure/bin/idle-gated:LINCE_IDLE_LOCAL=0
#   no-wire=target/next-backend/measure/bin/idle-gated:LINCE_IDLE_WIRE=0
# Build the binary first (through the guard), copy it out of the target directory:
#   cargo-guarded.sh backend test -p lince-cell --test idle --no-run
# Knobs: RUNS (3), SETTLE (s, 15), SECS (s, 20), DATA (~/.local/share/lince-interface/dev/cell).
set -eu
tools=/home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools
out=${1:?usage: measure-idle.sh <out-dir> <variant>...}
shift
[ $# -gt 0 ] || { echo "no variant" >&2; exit 2; }
mkdir -p "$out"
runs=${RUNS:-3}
data=${DATA:-$HOME/.local/share/lince-interface/dev/cell}

ambient() {
    local rc0 rc1
    rc0=$(cat /sys/class/drm/card1/gt/gt0/rc6_residency_ms 2>/dev/null || echo 0)
    sleep 1
    rc1=$(cat /sys/class/drm/card1/gt/gt0/rc6_residency_ms 2>/dev/null || echo 0)
    echo "time: $(date -Iseconds)"
    echo "load: $(cut -d' ' -f1-3 /proc/loadavg)"
    echo "top CPU users:"
    ps -eo pcpu,ni,comm --sort=-pcpu | head -6 | sed 's/^/  /'
    echo "GPU busy: $((100 - (rc1 - rc0) / 10)) % (1 s of RC6 residency)"
    awk '/MHz/ { s += $4; n++; if ($4 > m) m = $4 } END { printf "frequencies: mean %d MHz, max %d MHz\n", s / n, m }' /proc/cpuinfo
    echo "package: $(( $(cat /sys/class/hwmon/hwmon4/temp1_input) / 1000 )) °C"
}

"$tools/take-lock.sh" backend "the Cell at rest: $*"
trap '"$tools/release-lock.sh" backend' EXIT
start=$(date +%s)
if "$tools/wait-quiet.sh" backend 8 2> "$out/quiet.txt"; then echo "quiet: 0" >> "$out/quiet.txt"; else echo "quiet: 1 (measured anyway)" >> "$out/quiet.txt"; fi
ambient > "$out/ambient-before.txt"
for run in $(seq 1 "$runs"); do
    for variant in "$@"; do
        name=${variant%%=*}
        rest=${variant#*=}
        binary=${rest%%:*}
        extra=
        [ "$rest" = "$binary" ] || extra=${rest#*:}
        (
            export LINCE_DISCOVERY_INTERNET=0 LINCE_IDLE_DATA="$data" LINCE_IDLE_SETTLE="${SETTLE:-15}" LINCE_IDLE_SECS="${SECS:-20}"
            IFS=, ; for kv in $extra; do export "$kv"; done
            "$binary" --ignored --nocapture --test-threads=1 the_cell_at_rest
        ) > "$out/$name-$run.txt" 2>&1 || echo "$name run $run failed" >&2
    done
done
ambient > "$out/ambient-after.txt"
echo "$(( $(date +%s) - start )) s" > "$out/duration.txt"
