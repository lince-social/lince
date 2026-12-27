import argparse
import itertools
import json
import re
import subprocess

CASES = {
    "A Actions": """
        workspace_background_five_routes_share_durable_undo
        native_edits_use_the_engine_host_and_real_journal_receipts
        typing_coalesces_to_one_delta_and_lock_or_unmount_revokes_queued_work
        approved_sketch_becomes_one_durable_canvas_batch_with_native_targets_and_tokens
        only_the_live_local_editor_can_apply_its_proposal_once_without_queue_reentry
        source_inventory_is_stable_when_a_client_is_missing
        drives_independent_native_contracts_and_records_exact_owner_receipts
        a_command_finishing_after_an_empty_read_delivers_its_final_event
        attached_desktop_reports_only_observed_native_receipts
    """,
    "B Authority": """
        only_bounded_values_of_fixed_batch_members_can_vary
        a_component_slot_cannot_replace_the_property_or_bind_live_inputs
        canvas_slots_move_the_selected_placement_without_retargeting_the_request
        deferred_record_review_keeps_the_initiating_fiote_and_isolates_retries
        completed_canvas_requests_cannot_cross_an_origin_revocation_or_host_replacement
        scoped_workspace_action_keeps_its_origin_and_revocation_cancels_delivery
        fiote_workspace_grant_is_scoped_to_one_conversation_and_survives_the_next_turn
        a_workspace_switch_or_stop_invalidates_even_a_dispatched_write
        a_previously_visible_control_cannot_confirm_after_becoming_operator_only
        fiote_cannot_turn_a_behavior_grant_into_a_workspace_or_profile_grant
        only_a_local_operator_can_bind_a_named_input_to_a_fixed_color_property
    """,
    "C Composition": """
        changing_the_room_keeps_an_attached_light_with_its_owner_through_recovery
        room_membership_never_reparents_unrelated_or_protected_group_members
        approved_nested_edits_preserve_local_values_and_handlers_across_reorder_and_undo
        native_authored_parts_keep_links_and_geometry_on_group_detach_and_color_reset
        a_store_item_and_a_castle_are_placed_saved_declared_and_restored
        a_button_cannot_guess_between_labels_or_use_another_group_or_a_note
        native_placement_is_exact_and_undo_preserves_manual_changes
        ownership_cycles_and_invalid_dimensions_reject_the_entire_batch
        copy_remaps_local_links_is_paused_replays_and_undoes_once
    """,
    "D Record effects": """
        overlap_constraints_resolve_names_before_checking_for_conflicts
        permissions_and_read_filters_are_checked_for_preview_and_apply
        stale_quantity_or_assertions_refuse_the_entire_change
        a_held_review_is_inert_and_release_requires_the_same_live_change
        held_review_detects_conflicting_rules_before_any_record_or_membership_change
        superseding_or_removing_a_review_releases_the_original_marker_once
        an_unreviewed_card_or_area_cannot_cross_an_armed_boundary_even_in_a_batch
        held_record_release_requires_an_authorized_preview_and_a_matching_journal_receipt
        a_reviewed_drop_cannot_change_preview_or_survive_revocation_or_layout_undo
        an_interruption_at_each_crossing_boundary_never_replays_a_record_effect
        recovery_does_not_adopt_another_actors_matching_receipt
        killed_host_rolls_back_consequences_and_retries_the_durable_review_once
    """,
    "E Owner state": """
        owner_contract_describes_config_state_and_the_restricted_file_write_set
        unsupported_owners_or_versions_retain_an_inactive_slot_without_a_live_binding
        all_creation_paths_reject_grants_and_unclassified_or_active_saved_fields
        unclassified_settings_credentials_and_secret_links_do_not_become_file_fields
        calendar_state_checks_owner_ranges_and_preserves_disjoint_file_changes
        kanban_projects_nested_area_filters_as_fields_and_disarms_imported_effects
        simulation_rejects_private_or_unclassified_inputs_and_unarmed_files_are_portable
        checkpoints_omit_launch_commands_and_private_drafts_and_ignore_navigation
        copied_workspace_restores_native_content_local_controls_and_inert_programs
        a_pin_offset_survives_the_typed_mutation_and_native_projection
        transfer_checks_source_and_preserves_stack_and_position_through_undo
        multi_item_stack_undo_restores_order_and_detects_conflicts
    """,
    "F Reconciliation": """
        conflicting_file_change_retains_both_versions_after_restart
        disjoint_updates_are_one_request_conflicts_and_wiring_are_inert
        split_is_atomic_preserves_external_part_changes_and_combines_after_recovery
        unchanged_missing_malformed_and_unrecognized_files_are_never_overwritten
        a_renamed_definition_keeps_its_identity_after_restart_and_ambiguous_paths_pause
        replacement_links_never_select_an_external_workspace
        checkpoint_keeps_unrelated_handwritten_fields_after_restart
        updating_a_split_part_keeps_the_other_sources_and_handwritten_fields
        rereading_a_split_project_checks_bytes_ownership_and_cross_part_references
        retained_fields_keep_spacing_order_escapes_and_list_item_identity
        recover_old_limits_once_and_refuse_invalid_limits
    """,
    "G Lifetimes": """
        transient_receipts_undo_and_output_history_never_reach_recovery
        keep_is_a_durable_copy_of_only_the_chosen_layout_without_transient_history
        a_failed_keep_keeps_the_live_layout_and_does_not_publish_it_to_recovery
        discarding_forgets_undo_and_late_watcher_writes_cannot_recreate_the_layout
        shutdown_flushes_persistent_changes_and_excludes_scratch_data_from_every_recovery_file
        temporary_edits_cannot_shadow_global_preferences_or_durable_receipts
        encrypted_split_workspace_restores_only_its_referenced_files_as_an_inert_project
    """,
    "H Portable setup": """
        explicit_refresh_updates_only_the_reviewed_stable_inputs_and_preserves_local_overrides
        reject_undeclared_wrong_ambiguous_and_executable_inputs
        setup_expressions_only_select_from_reviewed_ids_and_do_not_execute_on_read
        read_only_choice_rejects_changed_bytes_and_withdrawn_grants_before_dispatch
        folder_review_covers_each_part_and_rechecks_the_picked_scope
        large_projects_round_trip_in_parts_but_never_partially_activate
    """,
    "I Appearance": """
        a_theme_switch_on_a_heavy_scene_restyles_in_place_and_the_style_tables_stay_bounded
        declaration_copies_paused_manual_override_pauses_one_property_and_undo_is_guarded
        paint_revoked_by_cell_source_or_replacement_requires_a_new_review
        semantic_part_reset_releases_only_that_property_and_requires_deliberate_resume
        workspace_copy_keeps_direct_semantic_assignments_and_rejects_unresolved_inputs
        configuring_a_face_cannot_bypass_the_manual_override_pause
        manual_retry_is_deduplicated_and_revocation_invalidates_queued_work
        restart_after_receipt_commit_does_not_repeat_model_or_sample
        a_receipt_can_activate_a_second_binding_but_a_cycle_has_a_terminal_outcome
        workspace_profile_placement_and_named_theme_report_the_same_winner_as_rendering
        karma_occurrences_review_release_and_keep_a_later_human_correction
        paint_uses_only_approved_colors_and_falls_back_without_authoring_changes
        withdrawing_a_profile_token_decision_preserves_existing_settings
        invalid_palettes_wrong_workspaces_and_non_paint_properties_are_atomic_refusals
        paint_and_undo_preserve_the_original_optional_placement_orientation
        repeated_style_and_nested_geometry_edits_keep_the_same_owner_and_validate
    """,
    "J Collaboration": """
        workspace_sharing_requires_direct_review_and_prevents_delegated_replay
        disjoint_card_crossings_keep_the_reviewed_base_and_target
        current_access_is_independent_of_presence_and_workspace_revision
        pending_proposals_do_not_survive_revoked_and_regranted_organ_authentication
        review_and_preview_recheck_the_original_author_without_borrowing_manager_authority
        shared_area_assignments_cannot_delegate_local_fiote_authority
        moving_an_area_previews_and_commits_all_crossings_once
        manager_snapshots_and_history_omit_policy_references_to_hidden_records
        presentation_never_reactivates_suspended_controls_or_changes_a_hit_target_without_review
        static_note_colours_need_review_and_receipts_never_restore_revoked_edit_authority
        catalog_is_an_independent_record_with_review_retry_and_fresh_workspace_authority
        network_workspace_merges_signed_edits_reconnects_retries_and_revokes
        capacity_load_merges_concurrent_edits_and_revokes_all_live_readers
        sustained_network_consequences_tolerate_slow_readers_and_connection_churn
    """,
    "K Runtime": """
        ten_fiote_canvas_edits_add_under_ten_kib_to_the_journal
        unchanged_workspaces_skip_component_projection
        reuse_only_verified_generated_parts_and_still_validate_the_entire_project
        native_stacking_and_appearance_survive_automatic_checkpoint_splitting
        capacity_rejects_unaccepted_gestures_and_keeps_settings_dirty
    """,
}

SHARDS = {"Stage tests", "Stage engine 1/3", "Stage engine 2/3", "Stage engine 3/3",
          "Stage store 1/2", "Stage store 2/2"}
SIZES = (10, 100, 1000, 10000)


def report(text):
    passing = {name.split("::")[-1] for name in re.findall(r"test ([\w:]+) \.\.\. ok\b", text)}
    failed = False
    for gate, cases in CASES.items():
        expected = set(cases.split())
        missing = expected - passing
        print(f"{gate}  {len(expected) - len(missing)}/{len(expected)}")
        for case in sorted(missing):
            print(f"  Missing or failed  {case}")
        failed |= bool(missing)
    return not failed


def check_optimized(paired, desktop, base):
    if f"Main {base}" not in paired:
        raise SystemExit("Paired timing used a different main revision")
    routes = set()
    for match in re.findall(r"workspace-background (\{.*?\})", desktop):
        sample = json.loads(match)
        if "route" in sample:
            routes.add((sample["placements"], sample["sample"], sample["route"], sample["undo"]))
    missing = set(itertools.product(SIZES, range(1, 4),
                                    ("inspector", "geist", "fiote", "karma", "lingua"),
                                    (True, False))) - routes
    if missing:
        raise SystemExit(f"Missing five-route samples {sorted(missing)}")
    for n in SIZES:
        for metric in ("frame", "feedback", "receipt"):
            for percentile in (95, 99):
                if f"| {metric} | {n} | p{percentile} |" not in paired:
                    raise SystemExit(f"Missing paired measurement {metric} {n} p{percentile}")
        if not re.search(rf"PROJECT {n} split=true .* reread_median_us=[1-9][0-9]* ", desktop):
            raise SystemExit(f"Missing split workspace reread measurement at {n}")
        for expected in (f"NATIVE accepted {n} ",
                         *(f"STYLE {n} {key} " for key in ("theme", "token", "nested"))):
            if expected not in desktop:
                raise SystemExit(f"Missing desktop measurement {expected}")
    print(f"Optimized  {len(routes)} route samples, {len(SIZES)} scales")


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def logs(run, sha, expected):
    details = json.loads(output("gh", "run", "view", str(run), "--json", "headSha,jobs,status,conclusion"))
    if details["headSha"] != sha or details["status"] != "completed":
        raise SystemExit(f"Run {run} is incomplete or tested a different commit")
    if details["conclusion"] != "success":
        raise SystemExit(f"Run {run} did not pass")
    jobs = {job["name"]: job for job in details["jobs"] if job["conclusion"] == "success"}
    if expected - jobs.keys():
        raise SystemExit(f"Missing jobs {expected - jobs.keys()}")
    results = []
    for name in sorted(expected):
        job = jobs[name]["databaseId"]
        log = output("gh", "api", "--allow-escape-sequences", f"repos/{{owner}}/{{repo}}/actions/jobs/{job}/logs")
        text = re.sub(r"\x1b\[[0-9;]*m", "", log)
        if "test result: FAILED" in text:
            raise SystemExit(f"Failed target in {name}")
        results.append(text)
    return "\n".join(results)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("tests", type=int)
    parser.add_argument("paired", type=int)
    parser.add_argument("desktop", type=int)
    args = parser.parse_args()
    sha = output("git", "rev-parse", "HEAD")
    base = output("git", "rev-parse", "origin/main")
    if output("git", "merge-base", sha, base) != base:
        raise SystemExit("Integrate main before checking acceptance")
    tests = logs(args.tests, sha, SHARDS)
    if not report(tests):
        raise SystemExit("Incomplete workspace coverage")
    check_optimized(logs(args.paired, sha, {"workspace-timing"}),
                    logs(args.desktop, sha, {"workspace-desktop"}), base)
    print(f"Required workspace tests passed on {sha}. Review advisory lint and the final diff.")


if __name__ == "__main__":
    main()
