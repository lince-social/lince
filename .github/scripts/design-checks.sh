set -euo pipefail
source .github/scripts/design-home.sh
trap 'rm -rf -- "$scratch"' EXIT
desktop=${1:-target/debug/lince}
results=${2:-target/design}
mkdir -p "$results"
"$desktop" drive --host headless --pictures "$results/frames" --report "$results/results.json" \
  crates/interface/verification/design/{gallery,organ-overview,organ-pages,organ-pt,26-limit-363,26-limit-364,26-width-big,25-contact-setting,25-record-direct,25-record-esc,26-queue-english,26-queue-pt,02-paintdark,02-paintlight,02-paintmoss,02-paintcomfypink}.case \
  crates/interface/cases/{components,protein-filter,design-search,design-lamps,design-lamps-reopen,edit-panel,edit-panel-narrow,design-selection,design-local,design-reopen,design-operation,design-isolation,transfers,transfers-reopen,fiote-frame,fiote-drafts,fiote-back,fiote-settings,fiote-retry}.case \
  crates/interface/cases/{design-title-359,design-title-360,design-labels,design-heat,design-garden}.case \
  crates/interface/cases/design-system-*.case
