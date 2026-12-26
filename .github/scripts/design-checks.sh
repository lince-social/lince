set -euo pipefail
source .github/scripts/design-home.sh
trap 'rm -rf -- "$scratch"' EXIT
desktop=${1:-target/debug/lince}
results=${2:-target/design}
mkdir -p "$results"
status=0
"$desktop" drive --host headless --pictures "$results/frames" --report "$results/results.json" \
  crates/interface/verification/design/{gallery,benches,mechanism,mechanism-reopen,mechanism-presets,kanban-move,kanban-reopen,kanban-refused,sync-setup,sync-pt,organ-overview,organ-pages,organ-pt,26-limit-363,26-limit-364,26-width-big,25-contact-setting,25-record-direct,25-record-esc,26-queue-english,26-queue-pt,02-paintdark,02-paintlight,02-paintmoss,02-paintcomfypink}.case \
  crates/interface/cases/{components,ailuros-assembly,ailuros-component-behavior,ailuros-component-behavior-reopen,ailuros-commodity-sheet,lingua-command,lingua-command-reopen,protein-filter,protein-lifecycle,design-search,design-lamps,design-lamps-reopen,edit-panel,edit-panel-narrow,design-selection,design-local,design-reopen,design-operation,design-isolation,transfers,transfers-reopen,fiote-frame,fiote-drafts,fiote-back,fiote-settings,fiote-retry,fiote-cross-account,fiote-cross-account-reopen,fiote-organ,fiote-organ-reopen,fiote-workspace,fiote-workspace-reopen}.case \
  crates/interface/cases/{design-title-359,design-title-360,design-labels,design-heat,design-garden}.case \
  crates/interface/cases/design-system-*.case \
  crates/interface/verification/design/{29-align,29-crystal,29-pipe,29-plies,29-region,29-repair-model,29-repeat-door,29-repeat-hinge,30-show-count,30-show-qty}.case || status=$?
if [[ ${STORE_GALLERY:-true} == true ]]; then
  gallery=crates/interface/verification/design/defaults.py
  python3 -B "$gallery" generate "$results"
  "$desktop" drive --host headless --pictures "$results/defaults/frames" --report "$results/defaults/results.json" \
    "$results"/defaults/cases/*.case >"$results/defaults/drive.log" 2>&1 || status=$?
  python3 -B "$gallery" gallery "$results"
fi
exit "$status"
