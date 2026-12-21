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
            private_urls questions_validate stopping_permission denying_permission \
            connection_check_requires_login_and_never_sends_a_prompt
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
    cases|desktop)
        mkdir -p fiote-out
        # Build the in-tree ACP peer with the app's dependency graph. It is
        # mounted separately for the drawing trial and never enters fiote-out.
        peer=(-p lince-fiote --features lince-fiote/test-agent --bin lince-acp-test-agent)
        if [[ $1 == desktop ]]; then
            cargo build --locked --release --target "$BUILD_TARGET" -p lince --bin lince --features instinct,park "${peer[@]}"
            binary=fiote-out/lince
            cp "target/$BUILD_TARGET/release/lince" "$binary"
            "$binary" --build-info > fiote-out/build-info.json
        else
            cargo build --locked -p lince-interface --bin lince-interface "${peer[@]}"
            binary=fiote-out/lince-interface
            cp target/debug/lince-interface "$binary"
        fi
        # The null host draws nothing: every wait and expectation but `painted`.
        run bash -c 'TMPDIR="$HOME" "$1" drive --keep --host null --suite fiote > fiote-out/fiote-cases.json' bash "$binary"
        # Publish only the examples reloaded from Custom Castles offline.
        # The EXIT trap removes the rest of the disposable workspace.
        if (( ${#failed[@]} == 0 )); then
            run cp -- "$scratch"/lince-drive-*/home/fiote-workspace/custom-castles/project-plan-*.castle fiote-out/project-plan.castle
            run cp -- "$scratch"/lince-drive-*/home/fiote-packing/custom-castles/road-trip-*.castle fiote-out/road-trip.castle
            run cp -- "$scratch"/lince-drive-*/home/fiote-chat/custom-castles/travel-card-*.castle fiote-out/travel-card.castle
            run cp -- "$scratch"/lince-drive-*/home/fiote-shopping/custom-castles/groceries-*.castle fiote-out/groceries.castle
        fi
        ;;
    pictures)
        # Draw the same executable as the null host. The provider is on loopback.
        binary=${2:-lince-interface}
        [[ $binary == lince || $binary == lince-interface ]]
        peer=target/debug/lince-acp-test-agent
        if [[ $binary == lince ]]; then peer="target/$BUILD_TARGET/release/lince-acp-test-agent"; fi
        test -x "$peer"
        bash .github/test-desktop.sh --image-only
        python3 -B institute/trails/design/evidence/fiote/review.py "$scratch/review"
        cp institute/trails/design/evidence/fiote/program{,-reopen,-login,-login-reopen,-narrow}.case.in "$scratch/review/"
        mkdir -p fiote-pictures
        docker run --rm --network none --user "$(id -u):$(id -g)" \
            --env RUST_MIN_STACK --env "FIOTE_BINARY=$binary" \
            --mount "type=bind,source=$PWD/fiote-out/$binary,target=/usr/local/bin/$binary,readonly" \
            --mount "type=bind,source=$PWD/$peer,target=/usr/local/bin/fiote-test-agent,readonly" \
            --mount "type=bind,source=$PWD/crates/interface/cases,target=/cases,readonly" \
            --mount "type=bind,source=$scratch/review,target=/review,readonly" \
            --mount "type=bind,source=$PWD/fiote-pictures,target=/pictures" \
            lince-desktop-test bash -eu -c '
                export HOME=$(mktemp -d)
                export XDG_RUNTIME_DIR="$HOME/run" XDG_CACHE_HOME="$HOME/cache"
                export XDG_STATE_HOME="$HOME/state" XDG_CONFIG_HOME="$HOME/config" XDG_DATA_HOME="$HOME/data"
                mkdir -m 700 "$XDG_RUNTIME_DIR"
                mkdir "$HOME/agent-work" "$HOME/agent-login" "$HOME/agent-narrow"
                for part in program program-reopen; do
                    sed "s|@work@|$HOME/agent-work|g" "/review/$part.case.in" > "$HOME/$part.case"
                done
                for part in program-login program-login-reopen; do
                    sed "s|@work@|$HOME/agent-login|g" "/review/$part.case.in" > "$HOME/$part.case"
                done
                sed "s|@work@|$HOME/agent-narrow|g" /review/program-narrow.case.in > "$HOME/program-narrow.case"
                dpkg-query -W mesa-vulkan-drivers
                "$FIOTE_BINARY" drive --host headless --patient --pictures /pictures \
                    /review/setup.case /cases/fiote-{frame,drafts,retry,accounts,services}.case /cases/fiote-ollama{,-reopen}.case \
                    /cases/fiote-chat{,-reopen}.case "$HOME"/program{,-reopen}.case \
                    "$HOME"/program-login{,-reopen}.case "$HOME/program-narrow.case" \
                    /cases/fiote-shopping{,-reopen}.case \
                    /cases/fiote-workspace{,-reopen}.case /cases/fiote-packing{,-reopen}.case /review/project-*.case \
                    /review/instructions-*.case /review/{compact,wide,narrow-chat,narrow-models,narrow-sketch,two-sketches,override,protein}.case \
                    /cases/protein-filter.case /review/stream.case > /pictures/fiote-pictures.json
                test "$(cat "$HOME/agent-work/hello.txt")" = "Hello from the agent"
                test "$(grep -cx session/prompt "$HOME/agent-work/requests")" = 5
                test "$(grep -cx session/prompt "$HOME/agent-narrow/requests")" = 1
                test ! -e "$HOME/agent-narrow/hello.txt"
                grep -qx session/load "$HOME/agent-work/requests"
                grep -q "\"choice\":\"right\"" "$HOME/agent-work/answer"
                test ! -e "$HOME/agent-login/signin"
                test "$(grep -cx authenticate "$HOME/agent-login/requests")" = 1
                test "$(grep -cx logout "$HOME/agent-login/requests")" = 1
                test "$(grep -cx session/new "$HOME/agent-login/requests")" = 4
                test "$(grep -cx session/set_config_option "$HOME/agent-login/requests")" = 2
                if grep -qx session/prompt "$HOME/agent-login/requests"; then exit 1; fi
            '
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
