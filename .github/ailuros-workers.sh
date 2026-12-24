#!/usr/bin/env bash
# Give the Actions runner a delegated cgroup for the same worker limits a desktop
# session provides. Keep the test process and all its workers under the runner UID.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true ]] || { echo "For GitHub-hosted runners only" >&2; exit 1; }

if [[ $1 != --delegated ]]; then
    # Pass the build environment explicitly. Avoid a shell command string:
    # the service manager would expand Bash array references before Bash runs.
    settings=()
    if [[ ${LINCE_STOP_TRIAL:-} == 1 ]]; then
        settings+=(--property=MemoryMax=320M --property=MemorySwapMax=0 --setenv=LINCE_STOP_TRIAL=1)
    fi
    for key in GITHUB_ACTIONS PATH HOME RUNNER_TEMP CARGO_HOME RUSTUP_HOME RUSTUP_TOOLCHAIN \
        CARGO_INCREMENTAL CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_TEST_DEBUG CARGO_TERM_COLOR \
        XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR WGPU_BACKEND LINCE_GEIST_TEST_WORKER \
        TMPDIR RUST_BACKTRACE XKB_CONFIG_ROOT LINCE_MCP_TEST_BIN \
        RUSTFLAGS RUSTC_WORKSPACE_WRAPPER RUST_MIN_STACK LINCE_REVISION LINCE_CI_LINKER LINCE_BUILD_ENVIRONMENT \
        LINCE_C3_TOOLCHAIN LINCE_ESPFLASH LINCE_BOUNDED_WORKER LINCE_REFERENCE_FMUS LINCE_IPC2581_XSD LINCE_CAD_WORKERS
    do
        [[ -v $key ]] && settings+=("--setenv=$key=${!key}")
    done
    exec sudo systemd-run --quiet --wait --pipe --collect \
        --uid="$(id -u)" --gid="$(id -g)" --working-directory="$PWD" \
        --property=Delegate=yes "${settings[@]}" /bin/bash "$0" --delegated "$@"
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
if [[ ${LINCE_STOP_TRIAL:-} == 1 ]]; then
    echo "$((256 * 1024 * 1024))" > "$LINCE_WORKER_CGROUP/test-runner/memory.max"
fi
exec "$@"
