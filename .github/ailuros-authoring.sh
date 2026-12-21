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
# Package installation and artifact unpacking share the runner's journal.
# Let their writeback settle before starting either version. Never pause or
# sample the machine during a pair. Record a busy start if it cannot settle.
python3 - >> "$out/authoring-storage.log" <<'PY'
from pathlib import Path
from time import monotonic_ns, sleep

pressure = Path("/proc/pressure/io")
if pressure.is_file():
    def snapshot():
        line = next(x for x in pressure.read_text().splitlines() if x.startswith("some "))
        return monotonic_ns(), int(line.split("total=")[1])

    quiet = 0
    start, waited = snapshot()
    for second in range(1, 31):
        sleep(1)
        end, total = snapshot()
        blocked = (total - waited) * 1000 / (end - start)
        print(f"before launch {second} s, I/O stall {blocked:.3%}")
        quiet = quiet + 1 if blocked < 0.01 else 0
        if quiet == 3:
            break
        start, waited = end, total
    else:
        print("The runner still has ongoing I/O after 30 s.")
PY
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
record before
status=0
taskset --cpu-list "$cpus" "$@" || status=$?
record after
exit "$status"
