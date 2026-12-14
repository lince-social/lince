#!/usr/bin/env bash
set -euo pipefail
umask 077

case "$REPLAY" in
    focus) selection=(--ids 1,7,10 --scales 1,10); rows=18; limit=2400 ;;
    all) selection=(); rows=90; limit=12600 ;;
    *) exit 2 ;;
esac
reports="$PWD/target/workspace-110-null"
mkdir -p "$reports"
cd target
sha256sum --quiet --check wf-quick.tar.gz.sha256
cd park-results
sha256sum --quiet --check SHA256SUMS
test "$(cat revision)" = "$LINCE_REVISION"
exe="$PWD/lince"
cp SHA256SUMS revision "$reports/"

root=$(mktemp -d)
export TMPDIR="$root" HOME="$root/lince-drive-110/home" LINCE_DISCOVERY_INTERNET=0 ALSA_CONFIG_PATH=/dev/null
export XDG_CONFIG_HOME="$HOME/config" XDG_DATA_HOME="$HOME/data" XDG_CACHE_HOME="$HOME/cache"
export XDG_STATE_HOME="$HOME/state" XDG_RUNTIME_DIR="$HOME/run"
testdir="$TMPDIR/lince-drive-110/case-0"
mkdir -m700 -p "$HOME"/{config,data,cache,state,run} "$testdir"
cd "$HOME"

python3 -IB "$FIXTURES/plan.py" --ci --output "$root/plans" --revision "$LINCE_REVISION" \
    --batch "$REPLAY" "${selection[@]}"
file="$root/plans/$REPLAY/$REPLAY.case"
plan="$root/plans/$REPLAY/$REPLAY.plan.json"
cp "$file" "$plan" "$reports/"
test "$(jq -er .revision "$plan")" = "$LINCE_REVISION"
test "$(jq -er '.rows | length' "$plan")" = "$rows"
printf '%s  %s\n' "$(jq -er .case_sha256 "$plan")" "$file" | sha256sum --check
export LINCE_WS110_SHOWOFF=1 LINCE_WS110_SEED=1
LINCE_WS110_VERIFY=$(jq -er '.runner_env.LINCE_WS110_VERIFY' "$plan")
export LINCE_WS110_VERIFY

code=0
timeout -k 8 "$((limit+15))" "$exe" drive --one "$testdir" --host null --limit "$limit" "$file" \
    >"$reports/drive.log" 2>&1 || code=$?
printf '%s\n' "$code" > "$reports/drive-exit"
if [[ -s "$testdir/journal.jsonl" ]]; then cp "$testdir/journal.jsonl" "$reports/"; fi
for report in "$HOME"/ws110-*.json; do
    if [[ -f "$report" ]]; then cp "$report" "$reports/"; fi
done
if [[ -s "$testdir/result.json" ]]; then
    cp "$testdir/result.json" "$reports/drive.json"
    jq -c '{case,passed,steps_run,steps_total,failed_steps,failure:(.failure|del(.tree)),verified_fragment,ws110_host}' "$reports/drive.json"
fi
if [[ $code != 0 ]]; then tail -20 "$reports/drive.log" | cut -c1-360; exit "$code"; fi
python3 -IB "$FIXTURES/reconcile.py" "$plan" "$reports/drive.json" "$HOME" --host null > "$reports/match.json"
jq -c 'del(.rest_probes)' "$reports/match.json"
jq -e --argjson n "$rows" '.rows == $n and (.rest_probes | length) == ($n + 1)' "$reports/match.json"
