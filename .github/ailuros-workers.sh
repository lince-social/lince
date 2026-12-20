#!/usr/bin/env bash
# Give the Actions runner a delegated cgroup for the same worker limits a desktop
# session provides. Keep the test process and all its workers under the runner UID.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true ]] || { echo "For GitHub-hosted runners only" >&2; exit 1; }

if [[ $1 != --delegated ]]; then
    # Preserve the runner toolchain, grants and scratch paths without putting the
    # environment in argv or the systemd journal. systemd reaps the entire unit.
    env -0 | sudo systemd-run --quiet --wait --pipe --collect \
        --uid="$(id -u)" --gid="$(id -g)" --working-directory="$PWD" \
        --property=Delegate=yes /bin/bash -c '
            mapfile -d "" -t vars
            exec env -i "${vars[@]}" /bin/bash "$@"
        ' bash "$0" --delegated "$@"
    exit
fi
shift

# cgroup v2 requires an empty parent before it can delegate the controllers.
group=$(sed -n 's/^0:://p' /proc/self/cgroup)
[[ $group == /* && $group != / ]]
export LINCE_WORKER_CGROUP=/sys/fs/cgroup$group
mkdir "$LINCE_WORKER_CGROUP/test-runner"
echo "$$" > "$LINCE_WORKER_CGROUP/test-runner/cgroup.procs"
echo '+cpu +memory +pids' > "$LINCE_WORKER_CGROUP/cgroup.subtree_control"
cat "$LINCE_WORKER_CGROUP/cgroup.subtree_control"
exec "$@"
