#!/usr/bin/env bash
# Keep the project, its journal, and both sides of a comparison on one
# disk-backed filesystem. Keep all file and directory syncs in the workload.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true ]]
program=$1
out=$RUNNER_TEMP/out
build=$(stat -c %d "$program")
root=$RUNNER_TEMP
# Prefer a distinct runner volume when present. Never substitute a memory
# filesystem for the journal or a verified save.
if mountpoint -q /mnt && [[ $(stat -c %d /mnt) != "$build" ]] &&
    [[ $(findmnt -T /mnt -n -o FSTYPE) =~ ^(ext4|xfs|btrfs)$ ]]; then
    root=/mnt
fi
fs=$(findmnt -T "$root" -n -o FSTYPE)
case "$fs" in
    tmpfs|ramfs) echo "A memory filesystem cannot measure durable edits" >&2; exit 1 ;;
esac
if [[ -w $root ]]; then
    scratch=$(mktemp -d "$root"/ailuros-timing.XXXXXXXX)
else
    [[ $root == /mnt ]]
    scratch=$(sudo mktemp -d /mnt/ailuros-timing.XXXXXXXX)
    sudo chown "$(id -u):$(id -g)" "$scratch"
fi
trap 'rm -rf -- "$scratch"' EXIT
export TMPDIR=$scratch
# The runner exposes two hardware threads of each core. Keep both
# versions on the same set of physical cores, one thread per core, even
# when a fresh profile is launched for each of the ten processes.
cpus=$(python3 - <<'PY'
from pathlib import Path
import os
cores = {}
for cpu in sorted(os.sched_getaffinity(0)):
    topology = Path(f"/sys/devices/system/cpu/cpu{cpu}/topology")
    siblings = (topology / "thread_siblings_list").read_text().strip()
    cores.setdefault(siblings, cpu)
print(",".join(map(str, cores.values())))
PY
)
{
    taskset -pc $$
    lscpu -p=CPU,CORE,SOCKET
    printf 'authoring cpus %s\n' "$cpus"
} >> "$out/authoring-storage.log"
# Do this once before the process starts, never between warm-up and
# measurement or during a pair. Include the baseline download volume.
sync -f "$program"
sync -f "$RUNNER_TEMP"
sync -f "$scratch"
record() {
    {
        printf '%s ' "$1"
        date --utc --iso-8601=ns
        findmnt -n -T "$program" -o TARGET,SOURCE,FSTYPE
        findmnt -n -T "$scratch" -o TARGET,SOURCE,FSTYPE
        cat /proc/diskstats
        if [[ -r /proc/pressure/io ]]; then cat /proc/pressure/io; fi
        grep -E '^(Dirty|Writeback):' /proc/meminfo
        grep -E '^cpu ' /proc/stat
    } >> "$out/authoring-storage.log"
}
printf '%q ' "$@" >> "$out/authoring-storage.log"
printf '\n' >> "$out/authoring-storage.log"
# Check once after the downloads and syncs, before either version runs.
# Unpaired build jobs also exercise correctness on a busy build machine.
mode=diagnostic
for arg in "$@"; do
    if [[ $arg == --baseline ]]; then mode=paired; fi
done
if python3 .github/ailuros-authoring-storage.py "$mode" >> "$out/authoring-storage.log"; then
    record before
else
    status=$?
    record blocked
    if [[ $status == 75 && $mode == paired && ${ALLOW_STORAGE_RETRY:-} == true ]]; then
        echo "::warning::Storage preflight blocked $GROUP before either executable ran."
        touch "$out/storage-blocked"
        exit 75
    fi
    echo "::error::Authoring storage preflight failed. See authoring-storage.log."
    exit 1
fi
status=0
if [[ ${LINCE_AUTHORING_WAITS:-} == 1 ]]; then
    [[ $mode == diagnostic ]] || exit 2
    taskset --cpu-list "$cpus" strace -ff -ttt -T -e trace=clock_gettime,fsync,fdatasync \
        -o "$HOME/sync" "$@" || status=$?
else
    taskset --cpu-list "$cpus" "$@" || status=$?
fi
record after
exit "$status"
