#!/usr/bin/env bash
# The Fiote work's own checks, one part per Actions job (.github/workflows/fiote.yml).
# Every part runs against empty application data in a scratch HOME.
set -euo pipefail

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
scratch=$(mktemp -d)
temporary_profile=false
container=
cleanup() {
    if [[ -n $container ]]; then docker rm "$container" >/dev/null; fi
    if [[ $temporary_profile == true ]]; then bwrap_profile | sudo apparmor_parser -R; fi
    if [[ -d $scratch/root ]]; then chmod -R u+w "$scratch/root"; fi
    rm -rf -- "$scratch"
}
trap cleanup EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset LINCE_DATA_DIR LINCE_INTERFACE_DATA WAYLAND_DISPLAY DISPLAY
export RUST_MIN_STACK=33554432

bwrap_profile() {
    printf '%s\n' 'abi <abi/4.0>,' 'profile fiote-ci-bwrap /usr/bin/bwrap flags=(unconfined) {' '  userns,' '}'
}

verify_isolation() {
    if ! command -v bwrap >/dev/null; then
        bash .github/actions/linux-build/ubuntu.sh bubblewrap
    fi
    local check=(bwrap --unshare-user --unshare-pid --unshare-net --disable-userns
        --clearenv --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 -- /usr/bin/true)
    if "${check[@]}"; then return; fi
    if [[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted && -f /proc/sys/kernel/apparmor_restrict_unprivileged_userns ]]; then
        bwrap_profile | sudo apparmor_parser -a
        temporary_profile=true
        "${check[@]}"
    else
        echo "An isolated bubblewrap command could not start" >&2
        return 1
    fi
}

if [[ ${GITHUB_ACTIONS:-} == true ]]; then
    case "${1:-}" in
        cell|coverage|castle|interface|connection|cases|desktop|binary|pictures|xeno-native|xeno-profiles) verify_isolation ;;
    esac
fi

# Report every failure of a part, not only the first.
failed=()
run() {
    echo "::group::$*"
    if ! "$@"; then failed+=("$*"); fi
    echo "::endgroup::"
}

case "${1:-}" in
    authority)
        run cargo test --locked -p engine --test multiple_roles --test auth_actions
        ;;
    xeno-native)
        cargo build --locked -p lince-interface --bin lince-interface
        mkdir -p target/xeno-walk
        install -s -m755 "${CARGO_TARGET_DIR:-target}/debug/lince-interface" target/xeno-walk/lince
        run target/xeno-walk/lince drive --host null --report target/xeno-walk/navigation.json \
            crates/interface/cases/fiote-{settings,keys,frame,history,organ}.case
        bash .github/test-desktop.sh --image-only
        mkdir -p "$scratch/content"
        run docker run --rm --network none --user "$(id -u):$(id -g)" -w /scratch \
            -e HOME=/scratch -e XDG_RUNTIME_DIR=/scratch/run -e XDG_CONFIG_HOME=/scratch/config \
            -e XDG_DATA_HOME=/scratch/data -e XDG_STATE_HOME=/scratch/state -e XDG_CACHE_HOME=/scratch/cache \
            -e LINCE_CONTENT=/scratch/content -e RUST_MIN_STACK="$RUST_MIN_STACK" \
            -v "$scratch:/scratch" -v "$PWD/target/xeno-walk:/results" \
            -v "$PWD/crates/interface/cases:/cases:ro" \
            -v "$PWD/crates/interface/verification/design:/design:ro" \
            -v "$PWD/crates/presentation-models/themes:/crates/presentation-models/themes:ro" \
            lince-desktop-test /results/lince drive --host headless \
            --pictures /results/frames --report /results/report.json \
            /cases/fiote-xeno.case /cases/fiote-xeno-cards.case /cases/fiote-xeno-actors.case /cases/fiote-xeno-iridescence.case \
            /design/organ-duplicate-names.case /design/organ-pt.case
        ;;
    xeno-profiles)
        run cargo test --locked -p lince-interface --lib -- \
            adapter::sync::tests::xeno_ canvas_host::desk::tests::verified_organ_tabs \
            canvas_host::desk::tests::xeno_pairing canvas_host::desk::tests::explicit_selection \
            adapter::boards::flow_tests::a_message_sent_in_a_fiote_thread
        run cargo test --locked -p lince-cell-services --lib -- fiote::tests::bootstrap:: fiote::tests::threads::inspecting_a_secondary_fiote fiote::stream::tests::
        run cargo test --locked -p lince-fiote --test castle_ledger
        ;;
    xeno)
        run cargo test --locked -p lince-fiote-castle -p lince-sync -p lince-controls --lib
        run cargo test --locked -p lince-boards --test threads
        ;;
    benchmark)
        mkdir -p fiote-out
        cargo test --locked --release --target "${BUILD_TARGET:-x86_64-unknown-linux-gnu}" -p lince-fiote --test stream_delivery --no-run \
            --message-format=json-render-diagnostics > "$scratch/compile.json"
        binary=$(jq -sr '[.[] | select(.reason == "compiler-artifact" and .target.name == "stream_delivery" and .profile.test and .executable) | .executable] | unique | if length == 1 then .[0] else error("Expected one streaming test executable") end' "$scratch/compile.json")
        install -m755 "$binary" "$scratch/stream_delivery"
        tar -C "$scratch" -czf fiote-out/stream_delivery.tar.gz stream_delivery
        ;;
    check)
        run cargo check --locked --tests -p lince-cell -p lince-cell-services -p transport -p engine -p lince-fiote \
            -p protein -p lince-fiote-castle -p lince-boards -p lince-component-hosts \
            -p lince-interface -p lince-records
        run cargo check --locked -p lince --no-default-features --features instinct
        ;;
    cell)
        run cargo test --locked -p lince-cell-services --lib fiote::
        run cargo test --locked -p lince-cell --test geist_karma fiote_turn
        # These ignored tests only need the in-tree agent. Never select the live
        # provider or owner credential fixtures in this job.
        run cargo build --locked -p lince-fiote --features test-agent --bin lince-acp-test-agent
        export LINCE_TEST_AGENT_BIN="$PWD/target/debug/lince-acp-test-agent"
        run cargo test --locked -p lince-cell-services --lib -- --ignored --test-threads=1 \
            agent_login_check_and_conversation_workflow \
            agent_question_answers_stay_on_the_question_and_cancel_when_the_turn_stops \
            working_directory_external_sessions_reopen_when_the_inherited_directory_changes
        ;;
    coverage)
        run cargo test --locked -p lince-cell --test geist_coverage
        run cargo test --locked -p lince --no-default-features --bin lince fiote_laboratory::
        run cargo build --locked -p lince --no-default-features --bin lince
        launcher="${CARGO_TARGET_DIR:-$PWD/target}/debug/lince"
        mkdir -p fiote-out
        tar -C "$(dirname "$launcher")" -czf fiote-out/laboratory.tar.gz lince
        socket="$scratch//lince-ui-$UID/mcp_00000000000000000000000000.sock"
        for bytes in 107 108 211; do
            runtime="$scratch/$(printf '%0*d' "$((bytes - ${#socket}))" 0)"
            mkdir -m 700 "$runtime"
            run env XDG_RUNTIME_DIR="$runtime" LINCE_MCP_TEST_BIN="$(realpath "$launcher")" \
                LINCE_MCP_TEST_BYTES="$bytes" cargo test --locked -p lince-cell-services --lib -- \
                --ignored exported_pairings_
        done
        ;;
    castle)
        run python3 -B crates/interface/verification/fiote/test_verify.py
        run cargo test --locked --no-fail-fast -p lince-fiote --lib --test connections --test streaming \
            --test native --test runtime --test workspace --test castle_ledger --test stream_delivery --test conversation
        run cargo test --locked -p lince-fiote --features test-agent --test acp -- \
            private_urls questions_validate stopping_permission denying_permission \
            streams_tools_and_resumes_without_replaying_old_messages \
            connection_check_requires_login_and_never_sends_a_prompt
        run cargo test --locked -p lince-boards --test threads
        run cargo test --locked -p lince-boards --lib threads::
        run cargo test --locked -p lince-fiote-castle
        run cargo test --locked -p engine --lib -- presence operation_origin::tests:: projection::tests::
        run cargo test --locked -p engine --test calls call_fiote
        run cargo test --locked -p engine --test command_queries
        run cargo test --locked -p engine --test file_sync_lingua -- \
            large_trail_record institute_farming_references a_slug_conflict
        run cargo test --locked -p lince-life --lib karma::commands::
        run cargo test --locked -p transport --features mcp --lib
        run cargo test --locked -p transport --test session fiote_writing
        run cargo test --locked -p transport --test native native_tools_discover_the_real_schemas
        run cargo test --locked -p protein --lib
        # Keyboard focus the Castle relies on (Tab, Shift+Tab as ISO_Left_Tab).
        run cargo test --locked -p lince-content --lib
        run cargo test --locked -p lince-stage --lib -- \
            scene::table::tests::a_whole_flush_fills_the_buffer_past_the_shadow clipboard:: live_list_follows
        run cargo test --locked -p lince-stage --test clipboard_null
        run cargo test --locked -p lince-stage --test input_null context_click_opens_a_menu
        run cargo test --locked -p lince-workspace --test edit_panel
        ;;
    interface)
        run python3 -B .github/scripts/geist_inventory_cases.py PrivateButton
        run cargo test --locked -p lince-media-components --lib calls::fiotes::
        run cargo test --locked -p lince-media --features native --lib native::sources::
        run cargo test --locked -p lince-media --features native --test loopback opus_and_av1_cross_native_peers_without_internet_or_capture
        run cargo test --locked -p lince-interface --lib -- \
            geist::coverage_tests::voice_tests canvas_host::desk::tests:: demeter::tests:: fiote driver::case::tests:: driver::provider::tests:: adapter::media::calls::agents:: \
            adapter::boards::threads::tests:: bold_and_italic_are_the_ui_familys_own_faces
        ;;
    connection)
        cargo build --locked -p lince-interface --bin lince-interface
        run python3 -B crates/interface/verification/fiote/chatgpt.py "${CARGO_TARGET_DIR:-target}/debug/lince-interface"
        run cargo test --locked --no-fail-fast -p lince-fiote -p lince-cell-services -p lince-fiote-castle --lib -- \
            communication::auth::tests:: fiote::tests::bootstrap:: \
            immediate_chatgpt_sign_in_waits dismissed_login_cancels
        ;;
    cases|desktop)
        mkdir -p fiote-out
        # Keep the matching ACP peer with the test executable, including on a failed walk.
        peer_args=(-p lince-fiote --features lince-fiote/test-agent --bin lince-acp-test-agent)
        if [[ $1 == desktop ]]; then
            if [[ ${REUSED_DESKTOP:-false} != true ]]; then
                cargo build --locked --release --target "$BUILD_TARGET" -p lince --bin lince --features instinct,park,facade
            fi
            cargo build --locked --release --target "$BUILD_TARGET" "${peer_args[@]}"
            binary=fiote-out/lince
            cp "target/$BUILD_TARGET/release/lince" "$binary"
            cp "target/$BUILD_TARGET/release/lince-acp-test-agent" fiote-out/
            "$binary" --build-info > fiote-out/build-info.json
            bash .github/scripts/build-identity.sh release fiote-out/build-info.json
        else
            cargo build --locked -p lince-interface --bin lince-interface "${peer_args[@]}"
            binary=fiote-out/lince-interface
            cp target/debug/lince-interface "$binary"
            cp target/debug/lince-acp-test-agent fiote-out/
        fi
        # The null host draws nothing: every wait and expectation but `painted`.
        run bash -c 'TMPDIR="$HOME" "$1" drive --keep --host null --suite fiote > fiote-out/fiote-cases.json' bash "$binary"
        # Publish only the examples reloaded from Custom Castles offline.
        # The EXIT trap removes the rest of the disposable workspace.
        if (( ${#failed[@]} == 0 )); then
            collect_example() (
                shopt -s nullglob
                files=("$scratch"/lince-drive-*/home/fiote-"$1"/workspaces/custom-castles/"$2"-*.{lingua,castle})
                if (( ${#files[@]} != 1 )); then
                    echo "Expected one saved $2 example, found ${#files[@]}" >&2
                    return 1
                fi
                cp -- "${files[0]}" "fiote-out/$2.${files[0]##*.}"
            )
            run collect_example workspace project-plan
            run collect_example packing road-trip
            run collect_example chat travel-card
            run collect_example shopping groceries
        fi
        run python3 -B crates/interface/verification/fiote/chatgpt.py "$binary"
        ;;
    binary)
        # A downloaded product should take exactly the same walks as CI.
        python3 -B crates/interface/verification/fiote/verify.py "${@:2}"
        ;;
    pictures)
        binary=${2:-lince-interface}
        [[ $binary == lince || $binary == lince-interface ]]
        peer=target/debug/lince-acp-test-agent
        if [[ $binary == lince ]]; then peer="target/$BUILD_TARGET/release/lince-acp-test-agent"; fi
        test -x "$peer"
        bash .github/test-desktop.sh --image-only
        mkdir -p fiote-pictures
        root="$scratch/root"
        mkdir -p "$root"
        container=$(docker create --network none lince-desktop-test /bin/true)
        docker export "$container" | tar --no-same-owner --exclude='dev/*' -xf - -C "$root"
        mkdir -p "$root"/{review,pictures,run,tmp,proc,dev,usr/local/bin,crates/interface/cases,crates/presentation-models/themes}
        touch "$root/usr/local/bin/$binary" "$root/usr/local/bin/fiote-test-agent" "$root/logic.json"
        "${LINCE_FIOTE_BWRAP:-bwrap}" --die-with-parent --new-session \
            --unshare-user --unshare-pid --unshare-ipc --unshare-net --unshare-uts \
            --ro-bind "$root" / --dev /dev --proc /proc --tmpfs /tmp --tmpfs /run \
            --ro-bind "$PWD/fiote-out/$binary" "/usr/local/bin/$binary" \
            --ro-bind "$PWD/$peer" /usr/local/bin/fiote-test-agent \
            --ro-bind "$PWD/crates/interface/cases" /crates/interface/cases \
            --ro-bind "$PWD/crates/presentation-models/themes" /crates/presentation-models/themes \
            --ro-bind "$PWD/crates/interface/verification/fiote" /review \
            --ro-bind "$PWD/fiote-out/fiote-cases.json" /logic.json \
            --bind "$PWD/fiote-pictures" /pictures --chdir / --clearenv \
            --dir /tmp/home --setenv HOME /tmp/home --setenv PATH /usr/local/bin:/usr/bin:/bin \
            --setenv RUST_MIN_STACK "$RUST_MIN_STACK" --setenv LANG C.UTF-8 \
            -- python3 -B /review/verify.py "/usr/local/bin/$binary" \
            --agent /usr/local/bin/fiote-test-agent --logic-report /logic.json --out /pictures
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
