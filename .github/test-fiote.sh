#!/usr/bin/env bash
# The Fiote work's own checks, one part per Actions job (.github/workflows/fiote.yml).
# Every part runs against empty application data in a scratch HOME.
set -euo pipefail

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA WAYLAND_DISPLAY DISPLAY
export RUST_MIN_STACK=33554432

# Report every failure of a part, not only the first.
failed=()
run() {
    echo "::group::$*"
    if ! "$@"; then failed+=("$*"); fi
    echo "::endgroup::"
}

case "${1:-}" in
    check)
        run cargo check --locked --tests -p lince-cell -p transport -p engine -p lince-fiote \
            -p protein -p lince-fiote-castle -p lince-boards -p lince-component-hosts \
            -p lince-interface -p lince-records
        run cargo check --locked -p lince --no-default-features --features instinct
        ;;
    cell)
        run cargo test --locked -p lince-cell --lib fiote::
        run cargo test --locked -p lince-cell --test geist_karma fiote_turn
        # These ignored tests only need the in-tree agent. Never select the live
        # provider or owner credential fixtures in this job.
        run cargo build --locked -p lince-fiote --features test-agent --bin lince-acp-test-agent
        export LINCE_TEST_AGENT_BIN="$PWD/target/debug/lince-acp-test-agent"
        run cargo test --locked -p lince-cell --lib -- --ignored --test-threads=1 \
            agent_login_check_and_conversation_workflow \
            agent_question_answers_stay_on_the_question_and_cancel_when_the_turn_stops \
            working_directory_external_sessions_reopen_when_the_inherited_directory_changes
        ;;
    coverage)
        run cargo test --locked -p lince-cell --test geist_coverage
        ;;
    castle)
        run cargo test --locked -p lince-fiote --lib
        # Every Fiote request has a control in the Castle that sends it, or a reason none does.
        run cargo test --locked -p lince-fiote --test castle_ledger
        run cargo test --locked -p lince-fiote --features test-agent --test acp -- \
            private_urls questions_validate stopping_permission
        run cargo test --locked -p lince-boards --test threads
        run cargo test --locked -p lince-fiote-castle
        run cargo test --locked -p engine --lib presence
        run cargo test --locked -p transport --lib
        run cargo test --locked -p transport --test session fiote_writing
        run cargo test --locked -p protein --lib
        # Keyboard focus the Castle relies on (Tab, Shift+Tab as ISO_Left_Tab).
        run cargo test --locked -p lince-content --lib
        run cargo test --locked -p lince-stage --lib scene::table::tests::a_whole_flush_fills_the_buffer_past_the_shadow
        ;;
    interface)
        run python3 -B .github/scripts/geist_inventory_cases.py PrivateButton
        run cargo test --locked -p lince-interface --lib -- \
            geist::coverage_tests::voice_tests canvas_host::desk::tests:: fiote driver::case::tests:: driver::provider::tests::
        ;;
    cases)
        cargo build --locked -p lince-interface --bin lince-interface
        mkdir -p fiote-out
        cp target/debug/lince-interface fiote-out/
        # The null host draws nothing: every wait and expectation but `painted`.
        run bash -c 'target/debug/lince-interface drive --host null --suite fiote > fiote-out/fiote-cases.json'
        ;;
    *)
        echo "Unknown part: ${1:-}" >&2
        exit 2
        ;;
esac

if (( ${#failed[@]} )); then
    printf 'Failed: %s\n' "${failed[@]}" >&2
    exit 1
fi
