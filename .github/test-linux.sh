#!/usr/bin/env bash
set -euo pipefail

# Keep Cargo and rustup available while tests run against empty application data.
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA
export RUST_MIN_STACK=33554432

if (( $# )); then
    application=$1
    failed=0
    desktop_suite() {
        local suite=$1
        shift
        if [[ -z ${LINCE_DESKTOP_REPORTS:-} ]]; then
            "$application" drive --suite "$suite" "$@" || failed=1
            return
        fi
        local report="$LINCE_DESKTOP_REPORTS/$suite.json"
        echo "::group::Desktop suite $suite"
        # Preserve the full report as an artifact. Printing a tree for every
        # mismatch can otherwise bury the first divergence in gigabytes of logs.
        if ! "$application" drive --suite "$suite" "$@" --revision "$REVISION" \
            --report "$report" >"$scratch/$suite.stdout"; then
            failed=1
            if [[ ! -s $report ]]; then tail -c 3000 "$scratch/$suite.stdout"; fi
        fi
        if [[ -s $report ]]; then
            python3 - "$report" <<'REPORT' || failed=1
import json, sys
result = json.load(open(sys.argv[1]))
print(result["passed"], "passed,", result["failed"], "failed")
for case in result["cases"]:
    failure = case.get("failure")
    if failure:
        print(case["case"], failure.get("line"), failure.get("reason", "")[:360])
REPORT
        fi
        echo "::endgroup::"
    }
    desktop_suite all --host headless
    # Keep saved-scene pairs together so each readback sees the preceding case's data.
    desktop_suite design --host headless
    # Check the merged executable, including provider recovery and canvas edits.
    desktop_suite fiote --host null
    desktop_suite geist --host headless --limit 600
    desktop_suite health --host null
    python3 crates/radio/tests/serial.py "$application" || failed=1
    exit "$failed"
fi

case "${TEST_SUITE:-all}" in
    all|components|design|engine|store|maps) ;;
    *) echo "Unknown test suite" >&2; exit 2 ;;
esac
selected() { [[ ${TEST_SUITE:-all} == all || $TEST_SUITE == "$1" ]]; }
if selected components; then
    cargo test --locked -p lince-private-data -p lince-stage-scene --lib
    cargo test --locked -p lince-lan -p lince-radio
    cargo test --locked -p lince-resources --features publication --test medicine
    cargo test --locked -p nucleus --lib transfer
    cargo test --locked -p lince-presentation-models -p lince-sync -p lince-spaces --lib
fi
if selected design; then
    # Local fixtures only. The signed-in Fiote session remains a separate review.
    cargo test --locked -p lince-interface --lib -- \
        driver::case::tests:: driver::ailuros_project::erc::tests:: driver::ailuros_project::bench::values::tests:: \
        canvas_host::desk::tests:: driver::compare_behaviors::tests:: \
        driver::steady_heat::tests:: region_review::tests:: \
        selected_option_contrast_does_not_regress_in_the_preset_themes
    cargo test --locked -p lince-controls --test controls
    cargo test --locked -p lince-boards --test threads -- \
        dragging_over_rendered_paragraphs_copies_the_selected_unicode_text
    cargo test --locked -p lince-records --test create
    cargo test --locked -p lince-stage --lib --test select_null -- \
        size_steps_in_edit_check_the_selection toolbar_width_steps
    cargo test --locked -p lince-workspace --lib --test palette -- \
        component::tests:: completion_names_the_consequence op_enter_on_an_exact_slug \
        op_arrows_tab_and_clicks_complete_without_running
fi
if selected engine; then
    cargo test --locked -p engine --test '*transfer*' --test transport_journey --test map_geometry
    cargo test --locked -p engine --test file_sync_lingua --test workspace_sync \
        --test karma_actions --test karma_editor -- \
        an_existing_record_without_a_baseline_requires_explicit_import \
        admission_separate_views_revocation_and_review_are_explicit \
        durable_history_receipts_and_inert_personal_drafts_survive_reopening \
        typed_program_actions_preserve_replay_actor_and_stale_cas \
        castle_commands_still_require_organ_authority
    # Fiote setup, accounts and runs in the Cell, with scripted providers and no live account.
    cargo test --locked -p lince-cell-services --lib fiote::
fi
if selected store; then
    cargo test --locked -p store --test 'transfer_*' --test transport --test memory_pool
fi
if selected maps; then
    cargo test --locked -p lince-map --features software --tests -- --test-threads=1
fi
