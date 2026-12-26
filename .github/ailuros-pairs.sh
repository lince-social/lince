#!/usr/bin/env bash
# Fetch before the timed step so neither executable inherits a job token.
# One fresh machine per cache state. Run both feature sets serially there.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && $GITHUB_REF == refs/heads/main ]]
[[ $TEMPERATURE == cold || $TEMPERATURE == warm ]]
[[ $GROUP == scale-audit || $GROUP == scale-release ]]
export RUNNER_TEMP="$RUNNER_TEMP/$GROUP"
out="$RUNNER_TEMP/out"
mkdir -p "$out"
program="$RUNNER_TEMP/candidate"
target=target/release/lince-interface
instrumentation=on
export FEATURES=test-clock,heap-audit
if [[ $GROUP == scale-release ]]; then
    instrumentation=off
    export FEATURES=test-clock
fi

if [[ $1 == fetch ]]; then
    source_run=${CANDIDATE_RUN:-$GITHUB_RUN_ID}
    revision=$GITHUB_SHA
    if [[ -n ${CANDIDATE_RUN:-} ]]; then
        revision=$(bash .github/ailuros-scale-revision.sh "$source_run")
    fi
    gh run download "$source_run" --repo "$GITHUB_REPOSITORY" \
        -n "ailuros-logs-$GROUP" -D "$RUNNER_TEMP/logs"
    cp "$RUNNER_TEMP/logs/program.log" "$out/program.log"
    cp "$RUNNER_TEMP/logs/machine.log" "$out/build-machine.log"
    grep -Fx "revision $revision" "$out/program.log"
    grep -Fx "features $FEATURES" "$out/program.log"
    grep -Fx "drive-authoring-cost-$TEMPERATURE 0" "$RUNNER_TEMP/logs/status.txt"
    gh run download "$source_run" --repo "$GITHUB_REPOSITORY" \
        -n "ailuros-binaries-$GROUP" -D "$RUNNER_TEMP/binaries"
    tar --zstd -xOf "$RUNNER_TEMP/binaries/binaries.tar.zst" "$target" > "$program"
    chmod 500 "$program"
    bash .github/ailuros-baseline.sh "$revision"
elif [[ $1 == compare || $1 == diagnose ]]; then
    [[ -z ${GH_TOKEN:-} && -z ${GITHUB_TOKEN:-} ]]
else
    exit 2
fi

# Verify the exact executable just before use, including the old build.
baseline="$RUNNER_TEMP/authoring-baseline/program"
check() {
    local digest
    digest=$(awk -v path="$target" '$2 == path && NF == 2 { print $1 }' "$1")
    [[ $digest =~ ^[0-9a-f]{64}$ ]]
    printf '%s  %s\n' "$digest" "$2" | sha256sum --check
}
check "$out/program.log" "$program"
check "$out/baseline.log" "$baseline"
[[ $1 != fetch ]] || exit 0
revision=$(awk '$1 == "revision" {print $2}' "$out/program.log")
[[ $revision =~ ^[0-9a-f]{40}$ ]]
export LINCE_REVISION="$revision"
unset LINCE_AUTHORING_WAITS
machine="$out/machine.log"
if [[ $1 == diagnose ]]; then machine="$out/replay-machine.log"; fi
{
    echo "revision $revision"
    echo "candidate run ${CANDIDATE_RUN:-$GITHUB_RUN_ID}"
    echo "workflow revision $GITHUB_SHA"
    echo "run $GITHUB_RUN_ID"
    echo "attempt $GITHUB_RUN_ATTEMPT"
    echo "temperature $TEMPERATURE"
    uname -a
    lscpu
    cat /proc/meminfo
    for governor in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do
        if [[ -r $governor ]]; then grep -H . "$governor"; fi
    done
    ldd "$program"
    ldd "$baseline"
} > "$machine"
scratch_profile() {
    local scratch
    scratch=$(mktemp -d "$RUNNER_TEMP"/profile.XXXXXXXX) || return 1
    export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
    export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
}
export RUST_MIN_STACK=33554432
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA
label=drive-pairs-$TEMPERATURE
report=$out/$label-report.json
run_pairs() {
    bash .github/ailuros-authoring.sh "$program" drive --host null \
        --suite ailuros-authoring-cost --limit 300 --baseline "$1" --trials 5 \
        --temperature "$TEMPERATURE" --instrumentation "$instrumentation" \
        --revision "$revision" --report "$2" > "$3" 2>&1
}
if [[ $1 == diagnose ]]; then
    # Always after BOTH comparisons. Never overwrite paired data or its exit status.
    export LINCE_AUTHORING_WAITS=1
    replay() (
        local trace="$out/waits-$TEMPERATURE" log="$out/$2.log" revision
        if [[ $2 == baseline ]]; then trace+=-baseline; fi
        revision=$(awk '$1 == "revision" {print $2}' "$log") || return 1
        export LINCE_REVISION="$revision"
        scratch_profile || return 1
        bash .github/ailuros-authoring.sh "$1" drive --host null \
            --suite ailuros-authoring-cost --limit 300 --temperature "$TEMPERATURE" \
            --instrumentation "$instrumentation" --revision "$revision" --report "$trace.json" \
            > "$trace.log" 2>&1 || return 1
        python3 .github/ailuros-authoring-waits.py "$trace.json" "$HOME/sync" "$log" "$TEMPERATURE" "$instrumentation" \
            | tee "$trace-summary.json"
    )
    status=0
    replay "$program" program || status=1
    replay "$baseline" baseline || status=1
    if [[ -s $report ]] && jq -e '.cases[0].paired.attempts | (length > 0) and all(.[]; .comparison.measurement_complete == true)' "$report" >/dev/null; then
        unset LINCE_AUTHORING_WAITS ALLOW_STORAGE_RETRY
        scratch_profile
        control="$out/control-$TEMPERATURE"
        result=0
        run_pairs "$program" "$control.json" "$control.log" || result=$?
        echo "control-$TEMPERATURE $result" >> "$out/status.txt"
        if [[ -s $control.json ]]; then
            python3 .github/ailuros-authoring-report.py "$control.json" "$TEMPERATURE" "$instrumentation" \
                --control | tee "$control-summary.json" || status=1
        else
            tail -c 3000 "$control.log"
            status=1
        fi
    fi
    exit "$status"
fi
scratch_profile
status=0
rm -f "$out/storage-blocked"
run_pairs "$baseline" "$report" "$out/$label.log" || status=$?
if [[ $status == 75 && ${ALLOW_STORAGE_RETRY:-} == true && -f $out/storage-blocked && ! -e $report ]]; then
    echo "$label blocked" > "$out/status.txt"
    echo "retry=$GROUP" >> "$GITHUB_OUTPUT"
    echo "Storage was busy before $label ($GROUP). Retry once on a fresh runner." >> "$GITHUB_STEP_SUMMARY"
    tail -c 3000 "$out/$label.log"
    exit 0
fi
if [[ -s $report ]]; then
    jq '.cases[].paired.comparison' "$report" | tee -a "$out/$label.log"
    python3 .github/ailuros-authoring-report.py "$report" "$TEMPERATURE" "$instrumentation" \
        > "$out/$label-independent.log" 2>&1 || status=1
    cat "$out/$label-independent.log" | tee -a "$out/$label.log"
    jq -r '.cases[].paired.comparison.authoring.repeated_increases[]?' "$report" |
        while read -r metric; do
            echo "::warning title=$label::Review $metric above 10% in multiple paired series"
            printf -- '- %s %s needs review for %s above 10%% in multiple paired series\n' \
                "$GROUP" "$label" "$metric" >> "$GITHUB_STEP_SUMMARY"
        done
else
    status=1
    tail -c 3000 "$out/$label.log"
fi
echo "$label $status" > "$out/status.txt"
exit "$status"
