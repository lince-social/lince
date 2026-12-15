#!/usr/bin/env bash
set -euo pipefail
umask 077

# Build against the unmodified product. Only run the three test executables
# after switching to a scratch profile with no inherited desktop settings.
test_binary() {
    local package=$1 features=$2
    cargo test --locked -p "$package" --features "$features" --lib --no-run \
        --message-format=json-render-diagnostics |
        jq -r --arg name "${package//-/_}" \
            'select(.target.name == $name and .profile.test and .executable != null) | .executable'
}

stage=$(test_binary lince-stage measure)
content=$(test_binary lince-content measure)
app=$(test_binary lince-interface lince-wire/test-clock,lince-interface/measure)
test -x "$stage"
test -x "$content"
test -x "$app"
root=$(mktemp -d)
export TMPDIR="$root" HOME="$root/lince-drive-110/home" LINCE_DISCOVERY_INTERNET=0 ALSA_CONFIG_PATH=/dev/null
export XDG_CONFIG_HOME="$HOME/config" XDG_DATA_HOME="$HOME/data" XDG_CACHE_HOME="$HOME/cache"
export XDG_STATE_HOME="$HOME/state" XDG_RUNTIME_DIR="$HOME/run"
mkdir -m700 -p "$HOME"/{config,data,cache,state,run}
cd "$HOME"
"$stage" --test-threads=1 present::clock::tests native_button_reply_tracks_only_its_first_turn_until_each_flip \
    a_pending_same_turn_repaint_reserves_the_parent_slot_without_a_press \
    a_failed_staging_pin_stays_retryable | tee stage.log
grep -F 'a_nested_repaint_can_include_the_button_reply_without_moving_its_target ... ok' stage.log
grep -F 'an_idle_or_new_turn_is_immediate_and_a_repeat_never_waits_past_the_lead ... ok' stage.log
for name in native_button_reply_tracks_only_its_first_turn_until_each_flip \
    native_button_after_two_idle_periods_can_join_the_original_target \
    a_pending_same_turn_repaint_reserves_the_parent_slot_without_a_press \
    native_button_reply_keeps_its_target_on_both_sides_of_the_parent_callback \
    a_ready_reply_can_use_the_rest_of_the_chosen_refresh \
    a_failed_staging_pin_stays_retryable \
    first_upload_reprices_an_armed_flat_frame_without_retargeting_it \
    native_button_latch_respects_gpu_availability_and_program_pacing
do
    grep -F "$name ... ok" stage.log
done
"$content" --test-threads=1 jobs::tests | tee content.log
grep -F 'a_disconnected_queue_returns_the_original_input_without_running_either_closure ... ok' content.log
"$app" --test-threads=1 driver::inventory_ledger driver::panel::board_routing \
    driver::action_binding driver::object_hatch driver::character_detail driver::possess \
    driver::panel::tests::removing_the_laboratory_from_its_header_releases_the_open_panel \
    possession::tests driver::sensor_lamp driver::workflow_record driver::camera_feeds \
    driver::frame_inspection scene_doc::presentations scene_doc::delegation \
    place_fragment::tests driver::showoff | tee app.log
for name in reopening_preserves_the_delivery_and_its_receipt \
    opening_runs_on_a_worker_and_failure_permits_a_single_retry \
    durable_placement_edits_reject_duplicates_and_keep_a_refused_preview \
    a_removed_panel_never_reports_a_late_store_receipt \
    a_removed_panel_cannot_publish_a_late_open \
    blank_destination_preserves_the_bracket_grant_and_scene_metadata \
    removing_the_laboratory_from_its_header_releases_the_open_panel \
    leaving_placement_returns_focus_to_the_entry_control \
    a_saved_fiote_copy_and_its_manual_move_match_their_own_receipts \
    the_pinned_move_reopens_with_its_exact_receipt_and_focus \
    the_frame_inspection_agrees_with_the_fixture_and_refuses_after_revocation \
    the_camera_feeds_bench_attaches_follows_releases_and_saves_no_frame
do
    grep -F "$name ... ok" app.log
done
