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
    } >> "$out/authoring-storage.log"
}
printf '%q ' "$@" >> "$out/authoring-storage.log"
printf '\n' >> "$out/authoring-storage.log"
record before
status=0
"$@" || status=$?
record after
exit "$status"
