#!/usr/bin/env bash
set -euo pipefail

runner=$PWD/.github/test-linux.sh
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cd "$scratch"
export LOG="$scratch/log" LINCE_DESKTOP_REPORTS="$scratch/reports" REVISION=fixture
mkdir -p "$LINCE_DESKTOP_REPORTS" crates/radio/tests
cat > application <<'SH'
#!/usr/bin/env bash
set -eu
[[ $1 == drive && $2 == --suite && $4 == --host ]]
echo "$3 $5" >> "$LOG"
if [[ ${MISSING:-} == "$3" ]]; then exit 0; fi
printf '{"suite":"%s","passed":1,"failed":0,"total":1,"stopped":%s,"cases":[{"passed":true}]}\n' \
  "$3" "${STOPPED:-false}" > "${!#}"
[[ ${FAIL:-} != "$3" ]]
SH
chmod +x application
cat > crates/radio/tests/serial.py <<'PY'
import os
with open(os.environ["LOG"], "a") as log:
    print("radio", file=log)
PY
printf '%s\n' 'all headless' 'design headless' 'fiote null' 'geist headless' 'health null' radio > expected
bash "$runner" ./application > default.log
cmp expected "$LOG"
: > "$LOG"
bash "$runner" ./application general > general.log
[[ $(<"$LOG") == "all headless" ]]
if FAIL=design bash "$runner" ./application specialized > specialized.log; then exit 1; fi
cmp expected "$LOG"
if MISSING=all bash "$runner" ./application general > missing.log; then exit 1; fi
if STOPPED=true bash "$runner" ./application general > incomplete.log 2>&1; then exit 1; fi
if bash "$runner" ./application unknown 2>/dev/null; then exit 1; fi

cargo() {
    echo "$*" >> "$LOG"
    [[ $* != *transport_journey* || -z ${FAIL:-} ]]
}
export -f cargo
LOG="$scratch/commands" TEST_SUITE=all bash "$runner"
: > "$LOG"
for suite in components interface design engine fiote store maps; do
    if [[ $suite == engine ]]; then
        if TEST_SUITE=$suite FAIL=1 bash "$runner"; then exit 1; fi
        grep -q file_sync_lingua "$LOG"
    else
        TEST_SUITE=$suite bash "$runner"
    fi
done
cmp commands "$LOG"
grep -q -- '-p lince-cell-services --lib fiote::' "$LOG"
echo "Desktop and Rust test groups passed"
