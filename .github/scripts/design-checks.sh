set -euo pipefail
source .github/scripts/design-home.sh
trap 'rm -rf -- "$scratch"' EXIT
desktop=${1:-target/debug/lince}
results=${2:-target/design}
mkdir -p "$results"
status=0
if [[ ${SCALE_ONLY:-false} == true ]]; then
  sed -e 's/^case earth_hidpi$/case earth_native/' -e 's/^output 3200x2000 scale 2$/output 1600x1000/' \
    -e 's/^data "earth-hidpi"$/data "earth-native"/' crates/interface/cases/earth-hidpi.case > "$scratch/earth-native.case"
  "$desktop" drive --host headless --pictures "$results/frames" --report "$results/results.json" \
    crates/interface/cases/scale-{workspace,workspace-reopen,portal}.case \
    crates/interface/cases/earth-{placement,taps,edit,regions,ordinary,controls,brush,orbit,portal,grid,portal-grid,hidpi}.case \
    "$scratch/earth-native.case" crates/interface/cases/{graphics,graphics-reopen}.case
  exit 0
fi
cases=(
  crates/interface/verification/design/{gallery,karma,karma-reopen,command,command-recovery,benches,mechanism,mechanism-reopen,mechanism-many,mechanism-many-reopen,mechanism-presets,mechanism-selection,mechanism-pause,mechanism-gravity,mechanism-gravity-reopen}.case
  crates/interface/verification/design/{record-identity,record-identity-reopen,sands,sands-reopen}.case
  crates/interface/cases/{components,ailuros-assembly,ailuros-protoboard,lingua-command,lingua-command-reopen,design-search,transfers,transfers-reopen}.case
  crates/interface/cases/{fiote-workspace,fiote-workspace-reopen}.case
  crates/interface/verification/design/workspace/*.case
  crates/interface/cases/{edit-panel,edit-panel-narrow,park-shortcuts,park-shortcuts-narrow,design-selection,design-local,design-reopen,design-operation,design-isolation}.case
)
if [[ ${FOCUSED:-false} != true ]]; then
  cases+=(
    crates/interface/verification/design/{kanban-move,kanban-reopen,kanban-refused,sync-setup,sync-pt,organ-overview,organ-duplicate-names,organ-pages,organ-pt,ailuros-part-layout}.case
    crates/interface/verification/design/{26-limit-363,26-limit-364,26-width-big,25-contact-setting,25-record-direct,25-record-esc,26-queue-english,26-queue-pt}.case
    crates/interface/verification/design/{02-paintdark,02-paintlight,02-paintmoss,02-paintcomfypink}.case
    crates/interface/cases/{ailuros-component-behavior,ailuros-component-behavior-reopen,ailuros-commodity-sheet,ailuros-simulation-detail,ailuros-simulation-detail-reopen,protein-filter,protein-lifecycle,design-lamps,design-lamps-reopen}.case
    crates/interface/cases/{fiote-frame,fiote-drafts,fiote-back,fiote-settings,fiote-retry,fiote-cross-account,fiote-cross-account-reopen,fiote-organ,fiote-organ-reopen}.case
    crates/interface/cases/{design-title-359,design-title-360,design-labels,design-heat,design-garden}.case
    crates/interface/cases/design-system-*.case
    crates/interface/verification/design/{29-align,29-crystal,29-pipe,29-plies,29-region,29-repair-model,29-repeat-door,29-repeat-hinge,30-show-count,30-show-qty}.case
  )
fi
"$desktop" drive --host headless --pictures "$results/frames" --report "$results/results.json" "${cases[@]}" || status=$?
if [[ ${STORE_GALLERY:-true} == true ]]; then
  gallery=crates/interface/verification/design/defaults.py
  python3 -B "$gallery" generate "$results"
  "$desktop" drive --host headless --pictures "$results/defaults/frames" --report "$results/defaults/results.json" \
    "$results"/defaults/cases/*.case >"$results/defaults/drive.log" 2>&1 || status=$?
  python3 -B "$gallery" gallery "$results"
fi
exit "$status"
