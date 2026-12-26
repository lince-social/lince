"""Run a revision's prebuilt Geist programs with no user profile or compiler.

Use --relocate once on a fresh bundle when the host lacks the build system's
dynamic linker. Use --full for withheld studies and the entire interface suite.
All effects and histories stay in a disposable Cell.
"""
import argparse
from decimal import Decimal
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import runpy
import subprocess
import sys
import tempfile
import time
import traceback


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


CONTRACTS = "test-laboratory-geist_contracts"
DISPATCH = "test-cell-geist_dispatch"
COVERAGE = "test-cell-geist_coverage"
FIOTE_CASES = [
    "fiote::agents::tests::thread_decisions_are_independent_and_cannot_be_reused",
    "fiote::tests::working_directory::project_access_is_local_to_one_thread_and_can_be_restricted_after_selection",
    "fiote::tests::calls_and_pairings::external_clients_restore_scopes_reject_stale_edits_and_revoke_the_listener",
]
JOURNEY = "captured_site_through_a_fresh_occupied_branch_and_authorized_undo"
HOST = "test-laboratory-geist_host"
INTERFACE = "test-interface-lince_interface"
LABORATORY = "test-laboratory-lince_laboratory"
HOST_PROBE = runpy.run_path(str(Path(__file__).with_name("geist_host.py")))
METERS = {"test-laboratory-geist_timing", "test-laboratory-geist_allocations"}
MEASURE = METERS | {"test-laboratory-geist_seeds"}
STAGES = [f"{n:02}" for n in range(1, 17)]
# Require real owner and integration cases independently of the
# reference examples. Each name must resolve to one retained Rust verdict.
JOINS = {
    "01": ("desktop_catalogue_preserves_history_and_projects_declared_aliases",
           "native_desktop_entries_offer_calls_without_private_payloads",
           "desktop_catalogue_uses_live_owner_descriptors",
           "engine_selectors_stay_fixed_while_the_record_value_can_change",
           "canvas_slots_move_the_selected_placement_without_retargeting_the_request",
           "manual_and_welcome_reuse_one_selected_joint_without_resetting_its_cooldown",
           "selected_joint_reads_actions_keep_and_release_are_distinct",
           "the_same_move_has_the_same_effect_native_or_delegated",
           "revoked_superseded_cancelled_and_absent_change_nothing_and_native_editing_continues",
           "a_delayed_answer_lands_only_when_what_it_read_is_unchanged",
           "deleting_a_delegated_occurrence_retires_its_delayed_move_without_spending_an_edit",
           "an_old_sender_cannot_cancel_a_fresh_hinge_role",
           "native_space_methods_require_their_live_mount_and_exact_review",
           "private_fiote_tokens_decisions_and_confirmations_deny_even_stale_controls",
           "all_nine_voice_actions_need_a_separate_local_choice_and_review",
           "mounted_simulation_commands_and_operations_reach_the_private_adapter",
           "canonical_binding_bytes",
           "desktop_templates_follow_live_placement_capabilities",
           "finite_width_and_choice_connections_are_explicit",
           "references_resolve_the_declared_name_and_refuse_ambiguity",
           "clip_duration_schema_and_codec_are_both_canonical_decimal_strings",
           "decimal_scale_is_applied_once_after_the_ratio",
           "kernel_forms_and_connections_work_without_a_mounted_desktop",
           "private_simulation_offers_worker_and_proposal_operations",
           "review_captures_the_local_selection_and_library_entries",
           "placement_dispatch_resolves_stable_room_and_anchor_ids",
           "changing_an_instance_preserves_the_independent_mesh_property",
           "desk_rejects_an_edit_outside_delegation",
           "imported_copy_edits_leave_the_source_pinned",
           "registered_action_accepts_button_rule_and_model_and_checks_its_units",
           "drives_independent_native_contracts_and_records_exact_owner_receipts",
           "attached_desktop_reports_only_observed_native_receipts",
           "physical_credentials_capture_and_external_requests_stay_with_the_operator",
           "private_native_pulses_recover_dispatch_without_repeating_the_effect",
           "interrupted_private_attempt_never_decodes_a_partial_or_damaged_frame",
           "a_delegated_bracket_design_matches_the_native_move_and_replays_once",
           "closing_the_focus_proposes_only_one_program_window",
           "mounted_file_change_waits_for_review_and_commits_once_through_the_cell",
           "dynamic_owner_must_match_its_declaration_and_withdraw_under_live_identity",
           "pinned_v1_and_v2_inputs_include_refused_layouts_and_hash_failures",
           "source_slots_reject_substitutions_duplicates_and_incompatible_clients",
           "reject_unbounded_routes",
           "graph_motion_and_media_have_independent_versioned_source_rows",
           "native_index_pages_declared_operations_without_mounting_the_owner",
           "unrelated_extension_rechecks_target_and_handles_lost_acknowledgement"),
    "02": ("finite_bob_reports_anchor_closure_separately_from_angular_integration",
           "visit_edges_are_independent_of_display_pause_and_reopen",
           "reserved_boundary_matches_checked_and_restores_earlier_receiver",
           "motion_units_follow_the_mounted_axis_and_refuse_address_and_domain_swaps",
           "action_fields_are_independent_and_converted_to_owner_units",
           "named_drive_uses_physical_ports_and_release_stops_paused_playback",
           "shared_boundary_rolls_back_memory_and_yields_to_manual_control",
           "shared_force_is_bounded_only_after_all_live_terms_and_withdrawals",
           "rotated_prismatic_rail_tracks_one_occurrence_and_reports_blocked_travel",
           "three_straight_legs_keep_positive_turn_and_stop_at_rest_across_cycles",
           "impulse_at_com_is_once_even_when_the_default_lever_is_offset",
           "explicit_feedback_drive_reaches_the_target_without_a_pose_write",
           "occupied_room_reopens_during_the_greeting",),
    "03": ("nested_live_group_deduplicates_rejects_cycles_and_fails_as_a_unit",
           "only_committed_crossings_reach_the_current_occupant",
           "protein_group_reselects_on_review_and_refuses_caller_supplied_members",
           "scoped_member_renewal_retires_only_the_affected_and_ranked_replies",
           "record_subscription_reserves_a_sentinel_and_owns_its_projection",
           "two_way_field_books_opposite_bounded_impulse",
           "nested_area_controls_share_limits_and_real_body_readback_across_solvers",
           "root_area_and_drive_share_the_same_bound_with_or_without_named_fields",
           "root_spatial_loads_require_a_coupled_joint_unless_excluded",
           "swept_nested_areas_need_simultaneous_occupancy_and_a_fresh_decision"),
    "04": ("native_studio_wind_compares_all_branches_and_reopens_the_selected_pair",
           "native_studio_clock_replays_the_kept_frame_and_bob_trace",
           "coupled_redesign_keeps_the_offset_hinge_zero_and_publishes_projected_rates",
           "gusts_drive_four_candidates_and_a_stopped_clock_fails",
           "wind_permission_method_product_and_step_limits_are_independent",
           "narrow_a_running_redesign_before_the_worker_delivers_then_cancel_the_replacement",
           "rejected_contact_growth_preserves_the_running_world_and_pending_boundary"),
    "05": ("engineering_choices_create_editable_reviewed_actions_and_reject_a_stale_board",
           "shared_fastener_and_grain_rebuild_only_dependent_operations",
           "recolouring_a_wall_leaves_all_physical_channels_and_the_surface_unchanged",
           "a_second_child_cannot_close_a_loop_on_the_tree_only_path",
           "native_studio_engineering_replays_board_die_and_single_fastener",
           "die_acceptance_requires_the_stack_and_both_independent_references",
           "editable_native_board_round_trips_as_a_worker_candidate",
           "assembly_keeps_the_actual_layout_and_fails_a_severed_sheet",
           "extraction_reports_both_reference_match_and_disagreement",
           "fastener_maps_a_numeric_face_through_the_tagged_request",
           "folding_sweep_detects_hidden_collision_in_either_direction",
           "hole_seat_stack_and_assumed_load_have_distinct_witnesses"),
    "06": ("independent_hillside_users_keep_identical_products_through_fiote_and_both_editors",
           "native_search_and_output_edits_resolve_like_a_provider_draft",
           "narrow_a_running_redesign_before_the_worker_delivers_then_cancel_the_replacement",
           "gusts_drive_four_candidates_and_a_stopped_clock_fails",
           "private_applications_roundtrip_without_a_provider",
           "selecting_welcome_locally_or_by_a_scripted_skill_preserves_the_same_hinge_trajectory",
           "budget_identity_and_cycle_fail_before_collection",
           "editing_the_draft_or_any_target_keeps_late_receipts_read_only",
           "behavior_editor_follows_the_selected_occurrence_and_refuses_an_empty_selection",
           "a_practice_step_accepts_only_its_own_confirmation",
           "selection_pages_use_owner_and_occurrence_and_release_only_the_chosen_revision",
           "proposal_obeys_the_live_revision_cancellation_and_operator_grant",
           "observing_the_same_room_keeps_targets_and_charges_prior_work",
           "scripted_and_native_entry_share_the_same_resolver_and_grant",
           "independently_fitted_onnx_matches_workers_decoding_masks_and_offline_reload",
           "sealed_experiment_rejects_wrong_digest_duplicate_fields_and_stale_authority",
           "authored_pair_survives_codec_and_exports_the_exact_controller",
           "common_starts_one_exam_and_portable_frozen_candidate",
           "reused_programs_restore_only_explicit_state_and_retire_after_leases",
           "cancelled_or_failed_load_only_releases_its_own_reservation",
           "local_and_scoped_fiote_run_the_same_saved_welcome_task_and_revision",
           "preparing_examples_requires_the_recording_grant_of_the_current_conversation"),
    "07": ("text_is_payload_only_and_missing_input_is_not_zero",
           "saved_behavior_reuses_training_coordinates_and_bounds_the_decoded_proposal",
           "registered_worker_learns_restarts_exports_and_replays_on_the_same_mapping",
           "settling_checkpoints_preserve_optimizer_and_withhold_the_exam",
           "settling_selection_runs_both_routes_and_reloads_on_each_seed",
           "correcting_a_declined_action_keeps_the_receipt_and_original_owner",
           "supervised_checkpoint_survives_a_private_branch_round_trip",
           "reinforcement_checkpoint_survives_a_private_branch_round_trip"),
    "08": ("mounted_carriage_crossings_share_one_drive_across_direct_rule_and_provider",
           "replaced_and_blocked_rail_never_falls_back_to_a_placement_edit",
           "karma_proof_and_synchronous_arithmetic_agree_when_reopened_offline",
           "a_valid_teacher_with_conflicting_choices_has_no_compact_rule",
           "brace_checks_both_deadband_edges_quiet_interval_and_restart",
           "chair_replay_and_clock_guard_do_not_need_the_classifier",
           "no_fitted_law_turns_inaction_into_a_zero_request",
           "two_named_projections_share_one_decision_and_persist_once",
           "restart_after_receipt_commit_does_not_repeat_model_or_sample",
           "carriage_crossings",
           "fresh_queries_resume_the_original_event_and_reuse_repeated_references",
           "malformed_numeric_output_is_not_zero_and_does_not_replace_a_good_sample",
           "manual_retry_reuses_its_result_and_equal_samples_remain_distinct",
           "saved_rule_carries_exact_input_into_signal_and_second_rule_once",
           "conversation_invokes_the_real_owner_but_cannot_rewrite_a_karma_grant",
           "offline_rule_lists_its_verified_dependencies_and_refuses_altered_precision",
           "timed_conversions",
           "mounted_event_is_one_decision",
           "recover_only_unapplied",
           "rail_owner_has_no_placement_fallback_or_stale_drive_authority",
           "slow_preview_cannot_pin_the_ordered_reserve",
           "processed_feed_preserves_five_ordered_pulses_under_preview_pressure",
           "a_reviewed_start_owns_bounded_ticks_until_rule_revision_or_stop",
           "pinned_binding_round_trips_and_has_no_implicit_defaults",
           "typed_events_have_stable_identity_and_match_only_their_declared_sources",
           "geist_preview_requires_a_recorded_reply_and_never_changes_live_state",
           "karma_is_a_self_contained_wind_product_after_reopening"),
    "09": ("clockwise_angles_wrap_at_the_half_open_boundary",
           "saturated_skill_queue_retires_the_whole_chain_without_refunding_its_budget",
           "reserve_both_numerical_lanes_before_preparing_and_never_evict_a_lease",
           "numerical_admission_requires_consistent_worker_costs_and_unwinds_on_cancellation",
           "import_refuses_unsupported_operations_and_bad_shapes_before_runtime",
           "internal_export_is_independent_of_training_state",
           "independently_fitted_onnx_matches_workers_decoding_masks_and_offline_reload",
           "local_and_scoped_fiote_run_the_same_saved_welcome_task_and_revision",
           "engine_selectors_stay_fixed_while_the_record_value_can_change",
           "recorded_media_checks_distinct_frames_patch_and_pcm",
           "each_audio_edge_runs_one_saved_karma_rule_even_without_a_display",
           "saved_behavior_reuses_training_coordinates_and_bounds_the_decoded_proposal",
           "geist_command_uses_stdin_keeps_private_output_out_of_history_and_checks_pins",
           "replacement_with_an_identical_guard_cannot_adopt_or_release_old_work",
           "interrupted_native_delivery_reopens_only_the_unacknowledged_record",
           "cancellation_and_interruption_retire_provider_tickets_without_resending",
           "cancelling_a_fiote_turn_withdraws_the_pending_provider_and_ignores_its_late_action",
           "service_and_local_controllers_share_reversible_per_feature_history",
           "structured_peer_gets_only_selected_channels_and_replay_is_offline",
           "imported_graph_is_validated_and_attachments_cannot_exchange_tickets",
           "isolated_provider_sessions",
           "private_worker_refuses_tainted_sessions_and_inherits_the_admission_deadline",
           "nested_events_cannot_silently_widen_retention",
           "guarded_shared_call",
           "a_headless_rule_transfers_a_structured_provider_to_independent_new_owners",
           "private_bindings_follow_the_authenticated_person_across_browser_sessions",
           "review_rechecks_record_permission_after_the_writer_loses_access",
           "a_lost_worker_ack_is_inspected_before_the_next_distinct_block",
           "a_private_worker_pins_one_principal_and_cannot_act_as_its_cell"),
    "10": ("trained_multistep_forecast_carries_fixed_inputs_through_owner_and_export",
           "retained_inputs_fit_four_levels_and_charge_the_shared_work_budget",
           "retained_inputs_are_canonical_and_bounded_on_both_sides_of_the_wire",
           "retained_inputs_cannot_mask_failed_inference_or_expose_unwired_backends",
           "retained_inputs_on_a_chain_use_the_projected_encoder_row",
           "only_proven_owner_inputs_can_be_fixed_across_a_forecast",
           "measured_forecast_reopens_with_the_same_fixed_inputs_in_candidate_world_and_export",
           "rankings_require_consistent_scores_winner_and_trajectory_before_preview",
           "same_hover_request_compares_native_learned_and_withdrawn_predictions",
           "placement_percentiles_exclude_the_cold_press_and_keep_sample_order",
           "fewer_verified_steps_cannot_hide_a_slow_or_disagreeing_bell_decision",
           "mounted_placement_survives_refinement_simulation_and_private_adoption",
           "tied_bell_plans_keep_the_canonical_winner_and_infeasible_search_abstains",
           "a_passive_or_actuated_simulation_feeds_the_same_prediction_project",
           "predictor_uses_applied_values_and_refuses_stale_or_missing_event_inputs",
           "independent_owner_survives_predictor_replacement_and_rejects_changed_generation",
           "measured_inputs_use_applied_levels_and_observation_identity",
           "simulated_forcing_is_explicit_and_uses_only_training_support",
           "unseen_observations_and_owner_refusals_withdraw_a_candidate",
           "exact_search_works_before_any_training_and_rechecks_the_action_limit",
           "indexed_recording_preserves_terminal_observations_and_effective_changes",
           "prefix_sharing_restores_recurrent_state_and_breaks_ties_by_index",
           "particle_forecast_matches_the_full_reference",
           "the_editor_can_reuse_clamped_or_refused_particle_journals_without_relabeling",
           "bell_predictions_never_replace_owner_contact_measurements"),
    "11": ("authorized_projection_is_bounded_and_continuations_are_bound_to_the_read",
           "sealed_regions_bind_the_query_head_principal_expiry_and_revocation",
           "cached_region_rechecks_the_live_projection_and_complete_read",
           "ten_thousand_items_stay_under_the_cap_and_one_edit_gives_a_delta",
           "a_context_continuation_cannot_cross_equal_epoch_branches",
           "restarted_fiote_refreshes_only_its_selection_and_retires_the_old_answer",
           "an_upstream_fill_outside_the_crop_increases_the_outlet_load",
           "catchment_pages_cross_edges_and_expire_with_the_grant",
           "bounded_projections_have_no_hidden_rows_or_cached_access_after_revocation",
           "a_dense_region_continues_with_no_duplicate_authorized_row",
           "small_wire_budget_cannot_hide_a_dense_nearby_scan"),
    "12": ("geometric_profile_and_optional_classes_never_replace_an_observed_identity",
           "capture_review_binds_a_promoted_tree_through_construction_and_offline_export",
           "captured_occurrence_moves_in_native_coordinates_and_undo_preserves_the_slot",
           "split_merge_and_reconnect_keep_the_selected_override",
           "later_depth_resolves_a_repeated_camera_without_inventing_parallax",
           "a_depth_tie_does_not_allocate_either_copy_as_stock",
           "desktop_shares_the_native_candidate_and_rechecks_generation_and_release"),
    "13": ("corrections_preserve_prior_receipts_and_never_consume_a_hold_twice",
           "recovery_has_one_visible_decision",
           "disjoint_reservations_keep_their_measurement_basis_across_restart",
           "measured_selection_becomes_a_cut_with_a_mask_and_a_bidirectional_audit",
           "native_model_weighing_recovery_and_undo_share_one_publication"),
    "14": ("ranker_is_advisory_and_rejects_stale_revisions",
           "replan_reuses_only_valid_calculations_and_matches_clean_replay",
           "hillside_inventory_and_occupied_room_publish_at_one_generation",
           "hauling_a_log_requires_a_clear_loading_cell_after_felling",
           "moved_retained_tree_invalidates_access_but_not_the_timber_batch",
           "a_bed_or_pile_cannot_close_the_only_outlet_of_a_neighbouring_cell"),
    "15": ("mutual_radios_use_distance_then_id_and_wait_for_actual_delivery",
           "crossing_replay_uses_the_captured_approach_and_actual_last_sample",
           "bridge_planners_screen_weak_stock_and_replan_real_removals",
           "bridge_layout_uses_the_requested_path_and_local_survey",
           "bridge_preview_uses_captured_water_depth_and_marks_reconstructed_scenes",
           "a_jump_uses_the_entered_floor_and_a_triangle_ignores_it",
           "action_fields_are_independent_and_converted_to_owner_units",
           "a_fast_cart_must_touch_the_deck_between_integration_ticks",
           "a_kept_local_bridge_reopens_and_survives_only_the_supported_changes",
           "saved_chair_repeats_the_floor_exam_without_any_controller",
           "the_nine_scale_drawings_face_the_declared_perturbations",
           "chair_policy_moves_to_a_different_owner_only_after_review_and_releases_it",
           "editable_drawings_are_independent_of_owner_names",
           "generated_audio_drives_reusable_motion_with_clearance_and_history",
           "same_occurrence_moves_from_square_frequency_and_authorized_audio",
           "final_utterance_score_requires_identity_grant_and_deadline",
           "operator_grant_binds_private_photo_to_fixed_settings",
           "an_attached_camera_allows_only_one_silent_view",
           "revoking_access_before_inference_is_refused_and_releases_the_frame",
           "a_1080p_feed_is_decoded_into_one_shared_surface_and_never_through_a_pipe",
           "pixels_reach_fiote_only_when_granted_and_metadata_access_gets_no_reference",
           "fiote_and_the_native_control_see_the_input_change_as_the_fixture_says",
           "private_applications_roundtrip_without_a_provider",
           "visit_from_a_real_child_is_repeatable_after_reopen_and_relaunch",
           "continuous_evidence_and_withdrawal",
           "repair_search_sees_only_nominal_pushes_and_prefers_stability_reserve",
           "contact_reversal_measures_the_hidden_maximum_and_opposing_work",
           "experiment_uses_site_material_and_only_keeps_authorized_commands",
           "breakaway_and_coasting_match_the_closed_form_sliding_block"),
    "16": ("interrupted_provisioning_retries_each_unfenced_name_before_creating_the_lease",
           "grouped_products_stay_private_until_validation_and_recover_one_decision",
           "failed_group_staging_never_validates_and_reopening_reclaims_every_temporary",
           "recorded_media_checks_distinct_frames_patch_and_pcm",
           "recorded_media_peak_preserves_open_samples_and_transient_high_water",
           "only_the_same_durable_private_candidate_is_reused",
           "unsafe_candidate_paths_invalidate_prior_success",
           "equal_dispatch_outputs_and_release",
           JOURNEY,
           "independent_hillside_users_keep_identical_products_through_fiote_and_both_editors",
           "occupied_review_has_a_separate_authorized_visit",
           "post_install_control_replays_timed_steps_through_a_new_headless_owner",
           "post_install_control_has_the_same_native_effect_as_headless_rule",
           "native_query_to_exact_change_is_reviewable_replayable_and_idempotent",
           "registered_scenario_worker_seals_the_offer_and_its_replay",
           "shared_owner_reports_passive_checked_and_prepared_traces_without_wall_claims",
           "integrated_studies_one_worker_binary",
           "guard_tracks_one_setting_and_uses_the_native_domain"),
}


def join_report(output, report):
    attempts = {}
    for run in report["runs"]:
        for case, verdict in run.get("cases", {}).items():
            attempts.setdefault(case.split("::")[-1], []).append(dict(
                program=run["case"], source=run.get("source"), case=case,
                suite=run["outcome"], verdict=verdict, log_sha256=run["log_sha256"],
                suite_elapsed_ns=run["elapsed_ns"]))
    gaps = []
    joins = {}
    evidence = []
    for stage in STAGES:
        joins[stage] = {}
        for required in JOINS[stage]:
            matches = attempts.get(required, [])
            joins[stage][required] = matches
            observed = (matches[0]["verdict"] if len(matches) == 1 else
                        "missing" if not matches else "ambiguous")
            if len(matches) == 1 and matches[0]["suite"] != "pass":
                observed = "failed-suite"
            if observed != "ok":
                gaps.append(required)
            evidence.append(dict(
                version=1, stage=stage, revision=report["revision"], case=required,
                scope="fixture", comparator="single named Rust harness verdict",
                expected="ok", observed=observed, fixture_confirmed=observed == "ok",
                target_scene="unmeasured", attempts=matches))
    # Preserve ambiguous or missing rows too. A passing harness is evidence
    # for its declared fixture only, never a timing or deployed-scene claim.
    with (output / "case-evidence.jsonl").open("w") as stream:
        for item in evidence:
            stream.write(json.dumps(item) + "\n")
    report["stage_cases"] = joins
    route_gaps = runpy.run_path(str(Path(__file__).with_name("geist_routes.py")))["reconcile"](
        output, report, evidence)
    gaps.extend(route_gaps)
    report["unconfirmed_cases"] = gaps
    report["artifacts"] = {path.name: digest(path) for path in sorted(output.iterdir())
                           if path.suffix in {".json", ".jsonl"} and path.name != "report.json"}
    (output / "report.json").write_text(json.dumps(report, indent=2))
    return gaps


def collect_tests(status, output, report, selected):
    """Keep the exact named verdicts alongside the unmodified harness log."""
    program = status["case"]
    path = output / (program + ".log")
    content = path.read_text(errors="replace")
    status["log_sha256"] = digest(path)
    outcomes = re.findall(r"^test (\S+) \.\.\. (ok|FAILED|ignored)\b", content, re.M)
    status["cases"] = dict(outcomes)
    require(len(status["cases"]) == len(outcomes), f"Duplicate case in {program}")
    counts = re.search(
        r"test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; "
        r"(\d+) ignored; (\d+) measured; (\d+) filtered out", content)
    if not counts:
        require(status["exit_code"] != 0, "Test harness produced no summary")
        return
    status["tests"] = dict(zip(
        ("passed", "failed", "ignored", "measured", "filtered"), map(int, counts.groups())))
    if status["exit_code"]:
        return
    require(status["tests"]["passed"], f"{program} selected no passing tests")
    require(len({k for k, v in outcomes if v == "ok"}) == status["tests"]["passed"],
            "Missing or ambiguous case results")
    if program == "test-cell-services-lince_cell_services":
        for case in FIOTE_CASES:
            require(status["cases"].get(case) == "ok", f"Missing Fiote service verdict for {case}")
    if program == CONTRACTS:
        for stage in ([selected] if selected and selected != "16" else STAGES):
            require(any(k.startswith("g" + stage + "::") and v == "ok" for k, v in outcomes),
                    "No passing reference case for stage " + stage)
    if program == "test-interface-lince_interface" and report["full"]:
        rows = [json.loads(line.split(" ", 1)[1]) for line in content.splitlines()
                if line.startswith("GEIST_HILLSIDE ")]
        require(len(rows) == 1, "Missing or repeated mounted hillside trial")
        users = rows[0]
        require([u["route"] for u in users] == ["fiote", "direct", "expert"]
                and [u["provider_requests"] for u in users] == [1, 0, 0]
                and len({u["synthetic_operator"] for u in users}) == 3,
                "Hillside routes did not use separate operators or the approved provider count")
        proof = users[0]["evidence"]
        require(all(u["evidence"] == proof for u in users)
                and proof["alternatives"] >= 2 and proof["sun_hours"] >= 2.75
                and set(proof["products"]) == {"Scene", "Ledger", "State", "Selection"},
                "Mounted hillside tasks, grants, quality or publications differ")
        (output / "hillside-users.json").write_text(json.dumps(users, indent=2))
    if program == "test-interface-geist_fixtures" and report["full"]:
        traces = [json.loads(line.split(" ", 1)[1]) for line in content.splitlines()
                  if line.startswith("GEIST_FIXTURE ")]
        require(len(traces) == 1 and traces[0]["id"] == "installed-lift", "Missing live owner trace")
        trace = traces[0]
        mounted = [json.loads(line.split(" ", 1)[1]) for line in content.splitlines()
                   if line.startswith("GEIST_MOUNTED ")]
        require(mounted == [{"trace":trace["trace"], "measured":trace["measured"]}],
                "Post-install control and headless owner outcomes differ")
        trace["mounted"] = mounted[0]
        require(trace["trace"] == [["1", "10000000", 0.25], ["5", "70000000", 0.125]]
                and math.isclose(trace["measured"], 0.375, rel_tol=1e-12, abs_tol=1e-12),
                "Unexpected post-install motion")
        (output / "fixture-trace.json").write_text(json.dumps(trace, indent=2))
    if report["full"] and any(name.endswith("::" + JOURNEY) for name in status["cases"]):
        rows = [json.loads(line.split(" ", 1)[1]) for line in content.splitlines()
                if line.startswith("GEIST_JOURNEY ")]
        require(len(rows) == 1 and rows[0].get("idle") is True,
                "The continuous occupied-site trial did not retire cleanly")
        record = rows[0]
        first, second = record["schedules"]
        require([first["workers"], second["workers"]] == [1, 2]
                and first["delivery"] == list(reversed(second["delivery"]))
                and first["recovery"]["committed"] is False and second["recovery"]["committed"] is True
                and first["undo"] == "conflict" and second["undo"] == "applied", record)
        for key in ("room", "reply", "ledger", "visitor", "places", "continuation"):
            require(first["owner"][key] == second["owner"][key], f"Worker schedule changed {key}")
        for run in (first, second):
            owner = run["owner"]
            require(all(run["exported"][key] == owner[key] for key in ("head", "reply", "places")),
                    "The offline export lost its source or geometry")
            require(owner["impulses"] == 1 and owner["flashes"] == 4 and owner["remaining_edges"] == 3
                    and owner["checkpoint_ns"] == "3150000000"
                    and owner["pending"] == owner["reservations"] == 0 and owner["places"] > 9,
                    "Incomplete visit, import or release")
        record.update(revision=report["revision"], source_program=program, log_sha256=status["log_sha256"])
        (output / "occupied-journey.json").write_text(json.dumps(record, indent=2))
    if program == "test-laboratory-geist" and report["full"]:
        require(status["cases"].get("integrated_studies_one_worker_binary") == "ok",
                "No joined trial sweep")
        # The worker matrix contains the measured values and explicit gaps.
        # Preserve its original bytes so that Matrix::reopen can validate it.
        rows = [line for line in content.splitlines()
                if line.startswith("{") and '"implementation_revision":' in line]
        require(len(rows) == 1, "Expected the retained worker matrix")
        matrix = json.loads(rows[0])
        require(matrix["implementation_revision"] == report["revision"], "Stale matrix")
        require([r["stage"] for r in matrix["coverage"]] == list(range(1, 17)),
                "Incomplete matrix")
        path = output / "matrix.json"
        path.write_text(rows[0])
        trials = matrix["trials"]
        labels = {}
        for line in content.splitlines():
            if not line.startswith("GEIST_SWING "):
                continue
            study = json.loads(line.split(" ", 1)[1])
            ppo = study["reinforcement"]
            name = "reinforce" if ppo else "learn"
            label = "Swing reinforcement (PPO)" if ppo else "Swing supervised"
            paired = [row for row in trials if row["fixture"] == label and row["seed"] == 7]
            require(type(ppo) is bool and name not in labels and study["seed"] == 7
                    and study["epochs"] == 4 and len(paired) == 2
                    and all(t["trace_digest"] == study["trace"] for t in paired)
                    and study["recommended"] in {"energy", "learned"}, study)
            for trial in paired:
                scores = {m["reference"]: m["observed"] for m in trial["measurements"]}
                require(study["successes"] == [scores[f"held starts at {n} degrees"] for n in (10, 20, 30)]
                        and scores["matched energy reference"] == 48
                        and study["reference"] == [16, 16, 16], study)
            expected = (f"Learned policy passed {sum(study['successes'])}/48 trials, "
                        f"energy control passed 48/48. Prefer {study['recommended']}")
            require(expected == study["summary"], study)
            labels[name] = expected
        require(set(labels) == {"learn", "reinforce"}, "Missing swing controller evidence")
        (output / "training-labels.json").write_text(json.dumps(labels, indent=2))
        checks = [m for trial in trials for m in trial["measurements"]]
        verdicts = {label: sum(m["verdict"] == label for m in checks)
                    for label in sorted({m["verdict"] for m in checks})}
        report["measurements"] = dict(path=path.name, sha256=digest(path),
                                     trials=len(trials), coverage=matrix["coverage"],
                                     feasible=sum(t["reported_feasible"] for t in trials),
                                     matching_replays=sum(t["repeated_trace"] is True for t in trials),
                                     comparisons=verdicts)
        print("Worker measurements", verdicts, flush=True)


def compare_matrices(first, second):
    """A different binary may take longer. The pinned evidence must be identical."""
    left, right = (json.loads(path.read_text()) for path in (first, second))
    require(left["implementation_revision"] == right["implementation_revision"],
            "Cannot compare matrices from different revisions")
    trials = left["trials"]
    require(len(trials) == len(right["trials"]) > 0, "Different or empty trial lists")
    fields = ("fixture", "mode", "operation", "ticket", "source", "input_digest", "observations",
              "evaluator", "suite", "authority", "roles", "enforcement", "seed", "steps",
              "trace_bytes", "trace_digest", "reported_feasible", "measurements", "repeated_trace")
    differences = []
    for index, (a, b) in enumerate(zip(trials, right["trials"])):
        changed = [key for key in fields if a[key] != b[key]]
        if changed:
            differences.append({"trial": index, "fixture": a["fixture"], "fields": changed})
    return {"reference_sha256": digest(first), "actual_sha256": digest(second),
            "trials": len(trials), "differences": differences}


def require(condition, detail):
    if not condition:
        raise AssertionError(str(detail))


def recorded_placement(data):
    """Recompute the warm press distribution independently of workflow milestones."""
    series = data["proxy"]
    times = series["warm_ns"]
    require(data["physical_display"] is False and series["seed"] == 23
            and re.fullmatch("[0-9a-f]{64}", series["candidate"])
            and series["warm_count"] == len(times) == 100
            and all(type(ns) is int and ns > 0 for ns in [series["cold_ns"], *times]),
            "Missing private placement observations")
    ranked = sorted(times)
    for field, rank in (("p50_ns", 50), ("p95_ns", 95), ("p99_ns", 99), ("worst_ns", 100)):
        require(series[field] == ranked[rank - 1], f"Inconsistent warm placement {field}")
    milestones = [data[k] for k in ("first_clickable_proxy_us", "refined_geometry_us",
                                    "verified_position_trial_us", "adopted_us")]
    require(all(type(us) is int and us > 0 for us in milestones)
            and milestones == sorted(milestones), "Invalid placement workflow milestones")
    ok = ranked[94] <= 100_000_000
    require(series["p95_limit_ns"] == 100_000_000 and series["budget_pass"] is ok,
            "Inconsistent placement deadline verdict")
    return dict(p95_ns=ranked[94], misses=[] if ok else ["placement_p95"])


def recorded_media_memory(data):
    """Recompute the decoded-source and plateau limits from measured observations."""
    require(data["version"] == 1 and data["case"] == "recorded-media-memory"
            and data["worker_processes"] == data["gpu_bytes"] == 0
            and data["exclusive"] is True and data["warm_opens"] == 4, "Wrong memory fixture")
    source = data["source"]
    video = 4 * 1920 * 1080 * 4
    photo = 1024 * 1024 * 4
    sound = 19200 * 2 * 2
    total = video + photo + sound
    require(source["gif_size"] == [1920, 1080] and source["gif_frames"] == 4
            and source["gif_frame_ms"] == 100 and source["photo_size"] == [1024, 1024]
            and source["audio_rate"] == 48000 and source["audio_frames"] == 19200
            and source["audio_channels"] == 2 and source["audio_sample_bytes"] == 2,
            "Unexpected media fixture dimensions or duration")
    require((source["gif_decoded_bytes"], source["photo_decoded_bytes"],
             source["audio_decoded_bytes"], source["decoded_bytes"]) == (video, photo, sound, total),
            "Count each decoded source exactly once")
    expected = source["expected_video_blake3"]
    def valid_hash(value):
        return re.fullmatch("[0-9a-f]{64}", value)

    require(len(expected) == len(set(expected)) == 4 and all(map(valid_hash, expected))
            and set(source["encoded"]) == {"gif", "png", "wav"}
            and all(r["bytes"] > 0 and valid_hash(r["blake3"]) for r in source["encoded"].values()),
            "Missing file identity or distinct expected pictures")
    cycles = data["cycles"]
    peak, baseline = data["peak_kib"], data["baseline_kib"]
    require(len(cycles) == 10 and 0 < baseline <= data["startup_peak_kib"] <= peak
            and 0 < data["final_kib"] <= peak, "Missing open, close or baseline")
    previous = data["startup_peak_kib"]
    reserved = 6 * (1920 * 1080 * 4 + 3200) + photo
    for i, row in enumerate(cycles, 1):
        require(row["generation"] == i and row["released"] is True and row["reserved_bytes"] == reserved
                and row["photo_blake3"] == source["encoded"]["png"]["blake3"]
                and row["windows"] == 24 and row["pulses"] == 2 and row["pcm_frames"] == 19200
                and row["verified_video_bytes"] == 24 * 1920 * 1080 * 4
                and row["video_blake3"] == expected, f"Missing decoded media or release in cycle {i}")
        require(previous <= row["peak_kib"] <= peak
                and all(0 < row[k] <= row["peak_kib"] for k in ("open_kib", "closed_kib")),
                f"Inconsistent memory observations in cycle {i}")
        previous = row["peak_kib"]
    growth = (peak - baseline) * 1024
    limit = total * 4
    require((data["growth_bytes"], data["limit_bytes"]) == (growth, limit), "Wrong source window")
    plateau = all(4 * max(r[k] for r in cycles[4:]) <= 5 * max(r[k] for r in cycles[:4])
                  for k in ("open_kib", "closed_kib"))
    checks = dict(source_pass=growth <= limit, application_pass=peak <= 8192 * 1024,
                  plateau_pass=plateau)
    require(all(data[k] is v for k, v in checks.items())
            and data["budget_pass"] is all(checks.values()), "Mismatched resident memory verdicts")
    return dict(decoded_bytes=total, growth_bytes=growth, limit_bytes=limit,
                misses=[k for k, v in checks.items() if not v])


def host_counters():
    """Optional host facts for a release measurement. Missing data stays unknown."""
    def lines(path):
        try:
            return Path(path).read_text(errors="replace").splitlines()
        except OSError:
            return []
    cpu = next((line.partition(":")[2].strip() for line in lines("/proc/cpuinfo")
                if line.startswith("model name")), None)
    stats = {}
    for line in lines("/sys/fs/cgroup/cpu.stat"):
        pair = line.split()
        if len(pair) == 2 and pair[1].isdecimal():
            stats[pair[0]] = int(pair[1])
    throttle = {}
    for kind in ("core", "package"):
        for counter in Path("/sys/devices/system/cpu").glob(
                f"cpu[0-9]*/thermal_throttle/{kind}_throttle_count"):
            value = lines(counter)
            if value and value[0].isdecimal():
                throttle[f"{counter.parents[1].name}-{kind}"] = int(value[0])
    # Keep the system-wide stall counters at the test boundaries. A delta
    # supplies context for a miss and never excuses it or changes a limit.
    pressure = {}
    for line in lines("/proc/pressure/io"):
        if match := re.fullmatch(r"(some|full) .* total=([0-9]+)", line):
            pressure[match[1]] = int(match[2])
    return {"cpu": cpu, "logical_cores": os.cpu_count(), "cgroup_cpu": stats or None,
            "throttle_counts": throttle or None, "system_io_stall_us": pressure or None,
            "gpu": "unused in the headless decision loop", "clock": "monotonic"}


def prepare(programs, bundle, relocate, *, host_only=False):
    for relative, expected in programs["sha256"].items():
        path = bundle / relative
        require(path.resolve().is_relative_to(bundle), relative)
        require(digest(path) == expected, f"Binary hash mismatch for {relative}")
    if not relocate:
        return ()
    libraries = bundle / "lib"
    loader = libraries / "ld-linux-x86-64.so.2"
    require(loader.is_file(), "Missing test loader")
    targets = (HOST,) if host_only else tuple(programs["programs"])
    for name in targets:
        subprocess.run([str(loader), "--library-path", str(libraries),
                        str(bundle / "patchelf"), "--set-interpreter", str(loader),
                        "--force-rpath", "--set-rpath", str(libraries),
                        str(bundle / name)], check=True)
    return targets


def scratch(directory):
    env = os.environ.copy()
    for name in list(env):
        if name.startswith(("LINCE_", "XDG_", "SSH_", "GITHUB_", "ACTIONS_", "GH_")):
            del env[name]
    for name in ("HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME",
                 "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "TMPDIR"):
        path = directory / name
        path.mkdir(mode=0o700, parents=True, exist_ok=True)
        env[name] = str(path)
    env.update(RUST_MIN_STACK="33554432", RUST_BACKTRACE="1", WGPU_BACKEND="vulkan")
    return env


def stage_process(name, argv, env, revision, host):
    """Give the full Actions interface suite the same limits as the Ailuros cases job."""
    if (name != "interface" or host.get("GITHUB_ACTIONS") != "true"
            or not revision or host.get("LINCE_GEIST_SOURCE_AUDIT") != revision):
        return argv, env
    # The helper checks the runner marker before requesting a delegated cgroup.
    # Keep that marker and the rest of the Actions environment out of the desktop.
    command = ["bash", ".github/ailuros-workers.sh", "env", "-u", "GITHUB_ACTIONS", *argv]
    return command, dict(env, GITHUB_ACTIONS=host["GITHUB_ACTIONS"])


def external_connection(send, job, schema):
    """Reopen the candidate after the independent trainer has exited."""
    artifact = job["artifact"]
    portable = send("model", task={"export": artifact})
    require(portable["version"] == 1 and portable["payload_bytes"] > 0, "Invalid policy envelope")
    imported = send("model", task={"Import": {"Portable": json.dumps(portable, allow_nan=False)}})
    require(imported["artifact"] == artifact, "Reimport changed the trained model identity")

    def policy(feature, period=1000000, connect=False):
        library = send("model", task={"library": dict(artifact=artifact, schema=feature,
                                                       period_ns=period, connect=connect)})
        require(all(p.get("provider") != "teacher" for p in library["providers"]),
                "The private trainer should already be disconnected")
        return next(r for r in library["policies"] if r["job"] == job["id"])

    changed = dict(schema, inputs=[dict(schema["inputs"][0], unit="m")])
    wrong = policy(changed)
    require(wrong["compatibility"] == "incompatible" and wrong["differences"], wrong)
    slower = policy(schema, period=2000000)
    require(slower["compatibility"] == "incompatible" and slower["differences"], slower)
    card = policy(schema, connect=True)
    require(card["present"] and card["compatibility"] == "same-interface", card)
    link = card["connection"]
    require(link["inert"] and link["period_ns"] == 1000000 and not link["prediction"], link)
    node = link["draft"]["runtime"]["graph"]["nodes"][link["node"]]
    kernel = node["processor"]
    require(kernel["artifact"] == artifact and kernel["kind"] == "model"
            and kernel["inputs"] == ["x0"] and kernel["outputs"] == ["y0"]
            and node["inputs"]["x0"]["source"] == {"from":"event", "path":"/observations/signal"}
            and link["projections"] == {"answer":"command0"}, link)
    # The library compares interfaces. The runtime must separately deny
    # missing observations and wrong shapes before running a model.
    missing = send("preview", draft=link["draft"], event={}, refuse="Missing input x0")
    wrong_shape = send("preview", draft=link["draft"], event={"observations":{"signal":[0.25]}},
                       refuse="Invalid input x0")
    # Exercise the same prepared kernel as the connected graph. These
    # cache assertions make no latency claim about the test machine.
    runtime = {"model":dict(artifact=artifact, inputs=[], outputs=kernel["outputs"])}
    task = dict(infer_artifact=runtime, budget_ms=60000)
    send("model", task=dict(task, retire=True))
    first = send("model", task=dict(task, prepare_only=True))
    second = send("model", task=dict(task, prepare_only=True))
    require(first["ready"] and first["shape"] == [1, 1] and not first["cache_hit"]
            and second["cache_hit"] and first["bytes"] == second["bytes"] > 0, [first, second])
    output, _ = send("model", task=dict(task, input=[0.25], state=[]))
    require(len(output) == 1 and math.isfinite(output[0]), output)
    return dict(connection=link, score=output[0], card=card["card"], job=job["id"],
                training=job["training"], trainer=job["trainer"], artifact=artifact,
                imported=imported["artifact"], cache_hits=[first["cache_hit"], second["cache_hit"]],
                compatibility=card["compatibility"], period_ns=link["period_ns"],
                mismatch=dict(unit=wrong["differences"], period=slower["differences"]),
                refusals=dict(missing=missing, shape=wrong_shape))


def control_record(send, artifact, *, external=None):
    """Reuse a newly trained policy against a native Record created in this run."""
    def enable(draft):
        ref = send("install", draft=draft)["binding"]
        send("change", binding=ref, change="enable")
        return ref

    def readback(call):
        rows = send("read", call=call)
        require(len(rows) == 1 and rows[0]["uid"] == call["subject"], rows)
        return rows[0]["quantity"]

    create = dict(owner="engine", member="create-record", version=1,
                  args=dict(kind="plain", head="Unseen test fixture", slug=None, quantity=0.25))
    source = enable(dict(name="Create a target", budget_ms=30000, runtime="rule",
                         reads={}, actions=[dict(call=create)]))
    origin = send("invoke", binding=source, ticket="new")
    require(origin["status"] == "committed", origin)
    uid = origin["effects"][0]["created"]
    send("change", binding=source, change="release")
    observation = dict(owner="protein", member="record", version=1, subject=uid,
                       args={"fields": ["uid", "quantity"]})
    before = readback(observation)
    require(isinstance(before, str) and Decimal(before) == Decimal("0.25"), before)
    actual = {"read": "/reads/current/0/quantity"}
    model = dict(artifact=artifact, inputs=[{"to-real": actual}], outputs=["choice"])
    projection = external["connection"]["projections"]["answer"] if external else "choice"
    score = {"read": f"/model/{projection}"}
    # The model selects a correction. Exact arithmetic stays in the Rule.
    difference = {"if": [{"less": [score, {"literal": 0}]},
                         {"literal": "0.125"}, {"literal": "0.375"}]}
    value = {"exact-text": {"sum-exact": [actual, difference]}}
    limits = {"decimal-text": dict(min=dict(value="0", scale=0), max=dict(value="1", scale=0))}
    write = dict(owner="engine", member="set-quantity-exact", version=1, subject=uid,
                 args=dict(amount="0"))
    action = dict(call=write, review=True, slots={"/amount":dict(domain=limits, value=value)})
    draft = dict(name="New link", budget_ms=60000, reads={"current":observation},
                 runtime=dict(model=model), actions=[action], result=score)
    event = None
    if external:
        # The original Rule restores this synthetic Record only. Changing
        # the binding and approving its proposed edit are separate grants.
        restore = dict(name="Restore original quantity", runtime="rule", budget_ms=60000,
                       reads={"current":observation},
                       actions=[dict(call=dict(write, args=dict(amount=before)), review=True)])
        current = enable(restore)
        link = external["connection"]
        # Connect the card's single declared observation to the native
        # quantity. Re-sample it for every decision, including after a write.
        draft = dict(link["draft"], name="Independent policy", budget_ms=60000,
                     reads={"current":observation}, actions=[action], result=score)
        graph = draft["runtime"]["graph"]
        graph["retain"] = True  # Synthetic evidence for offline replay.
        graph["nodes"][link["node"]]["inputs"]["x0"]["source"] = {
            "from":"formula", "expr":{"to-real":actual}}
        preview = send("preview", draft=draft, event=event)
        require(math.isclose(preview["decision"]["result"], external["score"], abs_tol=1e-6)
                and readback(observation) == before, preview)
        plan = send("revision-plan", binding=current, draft=draft)
        require(plan["changed"]["runtime"] and not plan["starts_enabled"], plan)
        refusals = external["refusals"]
        refusals["approval"] = send("switch", binding=current, draft=draft, approval="0" * 64,
                                    refuse="Approval expired")
        installed = send("switch", binding=current, draft=draft, approval=plan["approval"])
        ref = installed["binding"]
        require(installed["status"] == "inert" and ref["uid"] == current["uid"]
                and ref["revision"] == current["revision"] + 1, installed)
        refusals["inert"] = send("invoke", binding=ref, event=event, ticket="inert",
                                 refuse="Binding inactive")
        send("change", binding=ref, change="enable")
        declined = dict(binding=ref, ticket="declined")
        require(send("invoke", event=event, **declined)["status"] == "proposed", declined)
        require(send("review", accept=False, **declined)["status"] == "declined", declined)
        refusals["declined"] = send("review", accept=True, **declined, refuse="already decided")
        require(readback(observation) == before, "Declining a proposal changed the owner")
    else:
        ref = enable(draft)
    ticket = dict(binding=ref, ticket="correct")
    pending = send("invoke", event=event, **ticket)
    require(pending["status"] == "proposed" and readback(observation) == before, pending)
    expected = "0.375" if pending["decision"]["result"] < 0 else "0.625"
    accepted = send("review", accept=True, **ticket)
    require(accepted["status"] == "committed" and readback(observation) == expected, accepted)
    require(send("invoke", event=event, **ticket) == accepted, "Retry changed the accepted action")
    if external:
        require(math.isclose(accepted["decision"]["result"], external["score"], abs_tol=1e-6),
                "Applied a different policy from the preview")
        refusals["duplicate"] = send("review", accept=True, **ticket, refuse="already decided")
        late = dict(binding=ref, ticket="withdrawn")
        after_write = send("invoke", event=event, **late)
        require(after_write["status"] == "proposed" and
                after_write["reads"]["current"][0]["quantity"] == expected, after_write)
    released = send("change", binding=ref, change="release")
    if external:
        require(released["status"] == "released" and released["pending"] is None, released)
        refusals["withdrawn"] = send("review", accept=True, **late, refuse="Proposal withdrawn")
        refusals["released"] = send("invoke", binding=ref, event=event, ticket="after-release",
                                    refuse="Binding inactive")
    offline = send("replay", **ticket)
    require(offline["matches"] and not offline["external_calls"], offline)
    require(readback(observation) == expected, "Release or replay changed the native owner")
    evidence = dict(before=before, after=expected, receipt=accepted)
    if external:
        plan = send("revision-plan", binding=ref, draft=restore)
        original = send("switch", binding=ref, draft=restore, approval=plan["approval"])
        restored = original["binding"]
        require(original["status"] == "inert" and restored["uid"] == ref["uid"]
                and restored["revision"] == ref["revision"] + 1, original)
        send("change", binding=restored, change="enable")
        undo = dict(binding=restored, ticket="restore")
        require(send("invoke", **undo)["status"] == "proposed"
                and readback(observation) == expected, "Rollback ran without operator review")
        rolled_back = send("review", accept=True, **undo)
        restored_value = readback(observation)
        # The native owner can retain the scale of the intermediate quantity.
        # Keep both spellings and compare the exact decimal value.
        require(rolled_back["status"] == "committed" and isinstance(restored_value, str)
                and Decimal(restored_value) == Decimal(before),
                dict(message="The replacement Rule did not restore the original amount",
                     before=before, observed=restored_value, rollback=rolled_back))
        require(send("invoke", **undo) == rolled_back, "Rollback retried an owner effect")
        send("change", binding=restored, change="release")
        evidence.update({k:v for k,v in external.items() if k != "connection"})
        evidence.update(replay=ticket, restored=restored_value, rollback=rolled_back, released=released,
                        declined=declined["ticket"], withdrawn=late["ticket"])
    return evidence


def engineering(send, lab, output):
    """Select a native occurrence in this run and reopen the worker's new document."""
    board = json.loads(Path("crates/ecad/tests/fixtures/b43.json").read_text())
    instances = board["design"]["instances"]
    occurrence = sorted(instances, key=int)[0]
    # The fixture omits the board pose defaults. Compare the complete
    # serialized instance, including orientation, after the native edit.
    revised = dict(rotation_mdeg=0, mirrored=False)
    revised.update(instances[occurrence], label="Private trial")
    request = dict(operation="board", revision=board["revision"], source=board,
                   limits=dict(clearance=200000, min_width=200000, min_drill=250000,
                               min_ring=100000, edge=300000),
                   edits=[dict(op="instance", id=int(occurrence), value=revised)])
    def study():
        spec = dict(method=lab["engineering"]["method"], parameters="", trust_local=True,
                    input={"json": request}, inline_json=True)
        return send("model", task={"study": spec})
    first = study()
    result = first["result"]
    require(result["document"]["design"]["instances"][occurrence] == revised, result)
    require(result["source_digest"] != result["digest"], result)
    request.update(source=result["document"], revision=result["revision"], edits=[])
    reopened = study()
    require(reopened["result"]["source_digest"] == result["digest"], reopened)
    # Independent uniform sheet solution. Five squares at 100 ohms plus
    # two contacts at two ohms. Area is 500 cells of 100 nm² each.
    contacts = [[0, 5], [50, 5]]
    terminals = ["in", "out"]
    resistor = dict(layer=1, contact_layer=2, grid_nm=10, strip=[0, 0, 50, 10],
                    contacts=contacts, sheet_ohm=100, contact_ohm=2)
    request = dict(operation="die", layout=dict(resistor=resistor, cuts=[]),
                   reference_ohm=504, tolerance_ohm=0.001)
    teaching = study()
    require(teaching["result"]["response"] is None and
            "Missing process" in teaching["result"]["status"], teaching)
    request.update(
        process=dict(name="Generated two-terminal sheet", revision=1, grid_nm=10,
                     minimum_width_cells=2, minimum_space_cells=1, layers=[1, 2, 3],
                     sheet_ohm=100, contact_ohm=2, via_ohm=0, via_f=1e-15,
                     capacitance_f_per_m2=0.001, temperature_coefficient_per_k=0.001,
                     temperature_k=300, reference_temperature_k=300, terminals=terminals,
                     vias=[dict(at=point, from_layer=2, to_layer=3) for point in contacts]),
        circuit=dict(source_v=1, source_ohm=50, load_ohm=10000, frequency_hz=1e6, elapsed_s=1e-9,
                     terminals=terminals, reference_f=2.05e-15, tolerance_f=1e-18))
    characterized = study()
    measured = characterized["result"]["response"]
    require(abs(measured["series_ohm"] - 504) <= 0.001 and
            abs(measured["shunt_f"] - 2.05e-15) <= 1e-18 and
            measured["capacitance_agrees"] and characterized["result"]["matches_reference"] and
            math.isclose(measured["dc_out_v"], 10000 / 10554, abs_tol=1e-6), characterized)
    request["reference_ohm"] = 500
    disagreement = study()
    require(disagreement["result"]["matches_reference"] is False and
            "Outside" in disagreement["result"]["status"], disagreement)
    (output / "engineering.json").write_text(json.dumps(
        [first, reopened, teaching, characterized, disagreement], indent=2))

    # This unregistered drawing travels through the same study member as the
    # board. Changing only the controller changes the measured outcome.
    lift = dict(name="Rack lift", assumptions="Each stroke adds its full length before the next sample.",
                readings=[["height", "m", 0, 5, 0]], actions=[["stroke", "m", 0, 1, 0]],
                dynamics="x0+x1", step_ms=100, horizon=3, release=2, events=[],
                targets=[["height", 3, 3, [3, 3]]],
                variants=dict(raise_rack=[dict(actor="lift", read=["height"],
                                               change=["stroke"], text="1")]))
    request = dict(operation="experiment", study=dict(drawing=lift))
    authored = study()
    experiment = authored["result"]["experiment"]
    report = authored["result"]["report"]
    ordinary = report["ordinary"]
    controlled, released = report["comparisons"]
    require(not ordinary["feasible"] and ordinary["frames"][-1]["after"] == [0] and
            controlled["feasible"] and controlled["frames"][-1]["after"] == [3] and
            not released["feasible"] and released["withdrew_at"] == 2 and
            released["frames"][-1]["after"] == [2] and not released["frames"][-1]["actions"],
            report)
    request = dict(operation="experiment", study=dict(trace=dict(
        experiment=experiment, frames=controlled["frames"])))
    rescored = study()
    require(rescored["result"]["verdicts"] == controlled["verdicts"], rescored)
    (output / "private-experiment.json").write_text(json.dumps([authored, rescored], indent=2))

    # A moves out of range and returns before its delayed reply. B never
    # leaves and its first hold expires normally. C is explicitly excluded.
    bodies = [dict(id=i, incarnation=1, board=dict(mass_kg=0.2, height_m=0.9, speed_m_s=0))
              for i in (1, 2, 3)]
    members = [dict(id=i, xy_m=[i - 1.5, 0], listed=i != 2, excluded=i == 3,
                    grant="Granted") for i in (1, 2, 3)]
    frames = [dict(at_ms=i * 10, elapsed_ms=i * 5, centre_m=[x, 0, 1], members=members)
              for i, x in enumerate((0, 0.8, 0))]
    frames[0]["ask"] = [dict(id=1, target_m=1, deliver=2, valid_ms=40, wall_budget_ms=50),
                        dict(id=2, target_m=1, deliver=0, valid_ms=20, wall_budget_ms=50)]
    area = dict(mode="Inside", half_m=[1, 1, 1], margin_m=0.02, remember_ms=1000,
                action_budget=8, bodies=bodies, boundaries=frames)
    request = dict(operation="experiment", study=dict(area=area))
    live = study()
    a, b, c = live["result"]["boundaries"]
    subjects = [{n["id"]: n for n in row["members"]} for row in (a, b, c)]
    require(len(a["requests"]) == 2 and subjects[0][2]["holding"] and subjects[1][2]["holding"]
            and subjects[0][2]["generation"] == subjects[2][2]["generation"]
            and subjects[0][1]["generation"] != subjects[2][1]["generation"]
            and not subjects[2][1]["holding"] and not subjects[2][2]["holding"]
            and c["remaining"] == 7 and len(c["rejected"]) == 1
            and c["rejected"][0]["id"] == 1 and c["rejected"][0]["at"] == "delivery"
            and all("state" not in s.get(3, {}) for s in subjects), live)
    (output / "membership.json").write_text(json.dumps(live, indent=2))


def native_index(send, coverage, output):
    """Reconcile the source pages independently of live client availability."""
    query = dict(inventory=coverage["inventory"], limit=128)
    identities = set()
    counts = {}
    routes = {}
    links = {}
    with (output / "native-operations.jsonl").open("x") as rows:
        while query:
            page = send("discover", owner="native", query=query)
            require(page["inventory"] == coverage["inventory"], "Inventory changed during paging")
            require(page["entries"], "Empty inventory page")
            for key in ("case_sources", "lifecycle"):
                require(page[key] and links.setdefault(key, page[key]) == page[key],
                        f"Missing or inconsistent {key}")
            for entry in page["entries"]:
                owner, family = entry["owner"], entry["family"]
                require(entry["key"] not in identities, "Duplicate source operation")
                require(coverage["families"][family]["owner"] == owner, "Operation changed owner")
                contract = entry["contract"]
                require(entry["version"] == 1 and contract["authority"] and contract["delivery"]
                        and contract["semantics"] and contract["reference"]
                        and contract["verification"]["target_scene"] == "unmeasured",
                        "Incomplete operation contract or unsupported scene claim")
                for field in contract["arguments"].values():
                    require(field["projection"] and field["direction"] and "unit" in field,
                            "Incomplete argument contract")
                route = page["routes"][family]
                require(route["handlers"] and route["source"], "Missing implementation route")
                require(routes.setdefault(family, route) == route, "Route changed while paging")
                identities.add(entry["key"])
                counts[owner] = counts.get(owner, 0) + 1
                rows.write(json.dumps(entry) + "\n")
            query = page.get("next_query")
            require(not query or query["offset"] == len(identities), "Discontinuous inventory")
            require(len(identities) <= coverage["declared"], "Extra native operations")
    require(counts == {k: v["declared"] for k, v in coverage["by_owner"].items()},
            "Owner counts disagree with inventory")
    require(routes.keys() == coverage["families"].keys(), "Unaccounted operation family")
    required = {"motions", "desktop-events", "desktop-reads", "area-events", "experiments", "karma-actions",
                "karma-inputs", "graph-sources", "processors", "conversions", "delivery",
                "lifetimes", "media", "media-formats", "media-pixels", "media-samples", "overflow",
                "group-selectors", "state-boundaries", "graph-channels"}
    require(required <= routes.keys(), f"Missing families {sorted(required - routes.keys())}")
    (output / "native-routes.json").write_text(json.dumps(routes, indent=2))
    (output / "native-links.json").write_text(json.dumps(links, indent=2))


def journey(lince, env, directory, output):
    (directory / "cell").mkdir(mode=0o700)
    argv = [str(lince), "geist", "--directory", str(directory / "cell")]
    elapsed = []
    with (output / "headless.log").open("w") as log:
        with subprocess.Popen(argv + ["--stream"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=log, text=True, env=env) as process:
            def send(verb, *, refuse=None, **kwargs):
                before = time.monotonic_ns()
                process.stdin.write(json.dumps({"do": verb, **kwargs}) + "\n")
                process.stdin.flush()
                response = process.stdout.readline()
                require(response, "Cell closed. See headless.log")
                data = json.loads(response)
                elapsed.append((verb, time.monotonic_ns() - before))
                if refuse is not None:
                    require(isinstance(data, dict) and refuse in data.get("error", ""),
                            f"Expected {verb} to refuse with {refuse!r}, got {data!r}")
                    return data["error"]
                require(not isinstance(data, dict) or "error" not in data, data)
                return data

            try:
                report = send("coverage")
                (output / "coverage.json").write_text(json.dumps(report, indent=2))
                native_index(send, report, output)
                require(report["missing"] == 0, report["families"])
                require(report["status"] != "inconsistent", report["totals"])
                require(report["unavailable"] > 0, "Disconnected clients must be visible")
                lab = send("describe", owner="laboratory")
                engineering(send, lab, output)
                spec = dict(method="study.thermistor/1", trust_local=True,
                            input="B44 teaching load in the one-node stage 148 thermal ladder",
                            parameters=json.dumps(["5", "10", "0.004", "5", "128"]))
                result = send("model", task={"study": spec})
                page = send("read", call={"owner":"laboratory","member":"output",
                                         "version":1,"subject":result["output"]})
                require(page["done"] and len(page["bytes"]) == result["bytes"] > 0, page)
                config = lab["commands"]["config"]
                config.update(hidden=[3], epochs=2)
                channel = dict(name="signal", unit="1", kind="Real", min=-1, max=1)
                snap = dict(schema=dict(identity="fresh feature", revision=1, inputs=[channel],
                                        outputs=[dict(channel, name="answer")]), values=[0.25])
                def train(operation):
                    return send("train", operation=operation)
                samples = [dict(episode=i, input=[i/10], target=[0.25]) for i in range(8)]
                project = train({"Prepare": dict(snapshot=snap, period_ns=1000000,
                                                 config=config, rows=samples)})
                created = train({"Create": dict(project=project, method="Demonstrations",
                                                lifetime="Persistent")})
                task = {"id": created["id"]}
                train({"Enqueue": task})
                started = train({"Start": task})
                require(started["epoch"] == 1, started)
                end = train({"Wait": task})
                require(end["status"] == "Completed", end)
                external_job = {}
                def external(path):
                    send("provider", name="teacher", socket=str(path))
                    providers = send("model", task={"library": {}})["providers"]
                    require(any(p["provider"] == "teacher" and p["listener_matches"]
                                for p in providers) and str(path) not in json.dumps(providers), providers)
                    description = send("train", provider="teacher", operation="DescribeProvider")
                    job = send("train", provider="teacher", operation={"Create": dict(
                        project=project, method={"Provider": description}, lifetime="Persistent")})
                    job_id = {"id": job["id"]}
                    send("train", provider="teacher", operation={"Start": job_id})
                    trained = train({"Wait": job_id})
                    require(trained["status"] == "Completed" and trained["id"] == job["id"]
                            and trained["method"] == "Provider" and trained["epoch"] > 0, trained)
                    external_artifact = send("model", task={"job": job["id"]})["artifact"]
                    require(len(external_artifact) == 64, "No external artifact")
                    external_job.update(id=job["id"], artifact=external_artifact, trainer=description,
                                        training={key:trained[key] for key in
                                                  ("id", "method", "status", "epoch", "epochs")})
                    candidate = dict(name="live provider", reads={}, budget_ms=5000,
                                     runtime={"service": dict(provider="teacher",
                                              inputs=[{"read":"/event/x"}], outputs=["y"])},
                                     result={"read":"/model/y"})
                    value = send("preview", draft=candidate, event={"x":0.5})
                    require(value["decision"]["result"] == -0.25, value)
                    send("provider", name="teacher", socket=None)
                runpy.run_path(str(Path(__file__).with_name("geist_provider.py")))["serve"](external, env)
                artifact = send("model", task={"job": created["id"]})["artifact"]
                require(artifact and len(artifact) == 64, artifact)
                def library(period):
                    call = dict(owner="laboratory", member="library", version=1,
                                args=dict(artifact=artifact, schema=snap["schema"], period_ns=period))
                    page = send("read", call=call)
                    return next(row for row in page["policies"] if row["job"] == created["id"])
                require(library(1000000)["compatibility"] == "same-interface", artifact)
                require(library(2000000)["compatibility"] == "incompatible", artifact)
                draft = dict(name="independent observation", reads={}, budget_ms=60000,
                             runtime={"model": dict(artifact=artifact, inputs=[{"read":"/event/x"}],
                                                    outputs=["y"])}, result={"read":"/model/y"})
                event = dict(x=0.25)
                proposed = send("preview", draft=draft, event=event)
                key = send("install", draft=draft)["binding"]
                send("change", binding=key, change="enable")
                result = send("invoke", binding=key, ticket="first", event=event)
                require(result["decision"]["result"] == proposed["decision"]["result"], result)
                require(math.isfinite(result["decision"]["result"]), "Invalid inference")
                require(send("invoke", binding=key, ticket="first", event=event) == result,
                        "A retry changed the decision")
                source = dict(binding=key, ticket="first", episode=12, split="Train",
                              inputs=[{"read":"/event/event/x"}], correction=[-0.125],
                              note="Operator correction")
                sample = train({"Prepare": dict(snapshot=snap, period_ns=1000000,
                                                demonstrations=[source])})
                require(sample["rows"][0]["input"] == [event["x"]] and
                        sample["rows"][0]["target"] == source["correction"] and
                        sample["sources"][0]["corrected"] and
                        sample["sources"][0]["note"] == source["note"], sample)
                (output / "correction.json").write_text(json.dumps(sample["sources"], indent=2))
                send("change", binding=key, change="release")
                (output / "job.json").write_text(json.dumps({"artifact":artifact,"head":end,
                                                           "ticket":result,"timings_ns":elapsed}))
                correction = control_record(send, artifact)
                (output / "record.json").write_text(json.dumps(correction, indent=2))
                candidate = external_connection(send, external_job, snap["schema"])
                deployment = control_record(send, candidate["artifact"], external=candidate)
            finally:
                process.stdin.close()
                process.wait(timeout=60)
        require(process.returncode == 0, process.returncode)
        replay = subprocess.run(argv, env=env, text=True, input=json.dumps(
            {"do":"replay", "binding":key, "ticket":"first"}),
            stdout=subprocess.PIPE, stderr=log, check=True, timeout=60)
        answer = json.loads(replay.stdout)
        require(answer["matches"] and answer["external_calls"] == 0, answer)
        reopened = subprocess.run(argv, env=env, text=True, input=json.dumps(
            {"do":"replay", **deployment["replay"]}), stdout=subprocess.PIPE, stderr=log,
            check=True, timeout=60)
        answer = json.loads(reopened.stdout)
        require(answer["matches"] and answer["external_calls"] == 0
                and answer["trace"] == deployment["receipt"], "Retired policy replay changed after restart")
        deployment.update(offline_replay=True, external_calls=answer["external_calls"])
        (output / "external-deployment.json").write_text(json.dumps(deployment, indent=2))


def main():
    # The editor and Laboratory use different temporary profiles and workers.
    # Keep just the private generated fixture alive across those two processes.
    with tempfile.TemporaryDirectory(prefix="geist-handoff-", dir="/tmp") as handoff:
        run_suite(handoff)


def performance_program(only, exclusive):
    """Keep the Actions seed comparison independent of reference-host samples."""
    require(len(only) == 1 and only[0] in MEASURE | {HOST, DISPATCH},
            "Choose one performance program using --only")
    if only[0] != "test-laboratory-geist_seeds":
        require(exclusive == "1", "Isolate the reference host and set LINCE_GEIST_EXCLUSIVE=1")
    return only[0]


def run_suite(handoff):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--full", action="store_true")
    parser.add_argument("--performance", action="store_true",
                        help="Run the optimized training comparison and release meters from a measurement bundle")
    desktop = parser.add_mutually_exclusive_group()
    desktop.add_argument("--placement", action="store_true",
                         help="Measure the private mounted placement workflow alone in the desktop suite")
    desktop.add_argument("--media-memory", action="store_true",
                         help="Measure resident memory through private recorded media opens and closes")
    parser.add_argument("--relocate", action="store_true")
    parser.add_argument("--worker", type=Path,
                        help="Use another prebuilt Lince executable as the bounded study worker")
    parser.add_argument("--compare-matrix", type=Path,
                        help="Require the full trial traces to match another build of this revision")
    parser.add_argument("--revision")
    parser.add_argument("--only", action="append", default=[])
    parser.add_argument("--contract", "--plan-stage", choices=STAGES,
                        help="Run one group of contract tests. Group 16 runs all groups.")
    args = parser.parse_args()
    if args.contract:
        args.only.append(CONTRACTS)
    desktop_meter = ("geist::media::permission::source_memory::isolated_recorded_media_memory"
                     if args.media_memory else "geist::panel::site::generation::journey::isolated_placement_milestones"
                     if args.placement else None)
    if desktop_meter:
        require(not (args.full or args.performance or args.only or args.worker or args.compare_matrix)
                and os.environ.get("LINCE_GEIST_EXCLUSIVE") == "1",
                "Run one desktop measurement alone with LINCE_GEIST_EXCLUSIVE=1 and the bundled desktop worker")
        args.only.append(INTERFACE)
    bundle = args.bundle.resolve()
    output = args.output.resolve()
    require(output.is_relative_to(Path("target").resolve()), "Write evidence under target/")
    output.mkdir(mode=0o700, parents=True, exist_ok=True)
    require(not any(output.iterdir()), "Use a fresh evidence directory for each run")
    build = json.loads((bundle / "suite.json").read_text())
    meters = {INTERFACE} if desktop_meter else set()
    if args.performance:
        meters = {performance_program(args.only, os.environ.get("LINCE_GEIST_EXCLUSIVE"))}
    else:
        require(HOST not in args.only, "Use --performance for the host profiles")
    worker_name = "lince-laboratory-worker"
    if args.performance and worker_name + "-release" in build["programs"]:
        worker_name += "-release"
    if args.performance or desktop_meter:
        expected_programs = meters | ({"lince"} if desktop_meter else set())
        if meters & {"test-laboratory-geist_timing", DISPATCH}:
            require(args.worker is None, "Controller timing requires the bundled release worker")
            expected_programs.add(worker_name)
        require(expected_programs.issubset(build["programs"]), "Request the measurement programs when assembling the suite")
        for name in expected_programs:
            profile = build["programs"][name]["profile"]
            require(not profile["debug_assertions"] and profile["opt_level"] == "3",
                    f"Expected an optimized release meter for {name}")
    require(not args.revision or args.revision == build["revision"], "Wrong suite revision")
    # The isolated host executable runs all three probes in-process. Verify
    # the entire original bundle but avoid rewriting unrelated binaries just
    # before measuring the disk that holds the private branch.
    host_only = args.relocate and not args.full and meters == {HOST}
    relocated = prepare(build, bundle, args.relocate, host_only=host_only)
    if meters:
        # Relocation can dirty over a gigabyte just before the first press.
        # Finish writes to these private executables before starting the meter.
        for name in relocated:
            with (bundle / name).open("rb") as executable:
                os.fsync(executable.fileno())
    worker = args.worker.resolve() if args.worker else bundle / worker_name
    report = {"revision":build["revision"], "machine":platform.platform(),
              "hardware_budgets":"unmeasured", "full":args.full, "only":args.only, "runs":[],
              "suite_sha256":digest(bundle / "suite.json")}
    if host_only:
        report["host_program"] = HOST
        report["host_sha256"] = digest(bundle / HOST)
    elif DISPATCH in meters:
        # Cell uses Launcher::this_program for its numerical worker. Hash
        # the actual executable after relocation. The dispatch measurement
        # separately identifies the Python source used by the command paths.
        report["worker_program"] = DISPATCH
        report["worker_sha256"] = digest(bundle / DISPATCH)
    elif args.worker or (args.performance and worker.is_file()):
        report["worker_sha256"] = digest(worker)
    elif desktop_meter:
        report["desktop_meter"] = desktop_meter
        report["worker_sha256"] = digest(bundle / "lince")
    combine = (args.full and not args.performance
               and {INTERFACE, LABORATORY}.issubset(args.only or build["programs"]))
    def stage(name, argv=None):
        if args.only and name not in args.only:
            return
        print("Running", name, flush=True)
        started = time.monotonic_ns()
        status = {"case":name, "started_ns":time.time_ns(),
                  "source":build["programs"].get(name, {}).get("source")}
        try:
            # Unix socket names include the entire path. Keep temporary Cell
            # profiles short even when the evidence directory is deeply nested.
            # Measure the repository disk. /tmp can be a memory filesystem.
            base = output if name == HOST else Path("/tmp")
            with tempfile.TemporaryDirectory(prefix="geist-", dir=base) as raw:
                root = Path(raw)
                env = scratch(root)
                if combine and name in (INTERFACE, LABORATORY):
                    env["LINCE_GEIST_HILLSIDE_HANDOFF"] = handoff
                if (args.full and not args.only and not args.performance
                        and os.environ.get("GITHUB_ACTIONS") == "true"
                        and os.environ.get("LINCE_GEIST_SOURCE_AUDIT") == report["revision"]
                        and (name == "headless" or name.startswith("test-"))):
                    env["LINCE_GEIST_OWNER_RECEIPTS"] = name
                    if name == COVERAGE and "LINCE_DE440S" in os.environ:
                        env["LINCE_DE440S"] = os.environ["LINCE_DE440S"]
                if name == COVERAGE:
                    env["LINCE_GEIST_COVERAGE_CASES"] = str(output / "coverage-cases.jsonl")
                if name == "test-interface-lince_interface":
                    env["LINCE_GEIST_DESKTOP_CASES"] = str(output / "desktop-cases.json")
                if name in {DISPATCH, HOST, INTERFACE} and name in meters:
                    env["LINCE_GEIST_EXCLUSIVE"] = "1"
                if name in meters:
                    measurement = output / (name + ".json")
                    env["LINCE_GEIST_MEASUREMENT"] = str(measurement)
                    status["before"] = host_counters()
                    status["build"] = build["programs"][name]
                if (bundle / "xkb").is_dir():
                    env["XKB_CONFIG_ROOT"] = str(bundle / "xkb")
                # Only the desktop owns the world importer. Keep standalone
                # Laboratory comparisons on the chosen worker.
                mounted = name == "test-interface-lince_interface" and not args.worker
                if not host_only:
                    env["LINCE_GEIST_TEST_WORKER"] = str(bundle / "lince" if mounted else worker)
                if "lince" in build["programs"]:
                    env["LINCE_MCP_TEST_BIN"] = str(bundle / "lince")
                if argv:
                    with (output / (name + ".log")).open("w") as log:
                        limit = 21600 if name == DISPATCH and name in meters else (
                            21600 if name == "test-laboratory-geist_timing" else
                            7200 if args.full or name in meters else 1800)
                        argv, env = stage_process(name, argv, env, report["revision"], os.environ)
                        result = subprocess.run(argv, env=env, stdout=log, stderr=subprocess.STDOUT,
                                                timeout=limit)
                    status["exit_code"] = result.returncode
                    if name in {HOST, LABORATORY} and (name == HOST or args.full):
                        profile = measurement if name == HOST else output / "host-correctness.json"
                        status["host_failures"] = HOST_PROBE["collect"](
                            output / (name + ".log"), profile, reference=name == HOST)
                    if name in meters and measurement.exists():
                        status["measurement"] = measurement.name
                        status["measurement_sha256"] = digest(measurement)
                        if args.media_memory:
                            status["memory"] = recorded_media_memory(json.loads(measurement.read_bytes()))
                        if args.placement:
                            status["placement"] = recorded_placement(json.loads(measurement.read_bytes()))
                    if name.startswith("test-"):
                        collect_tests(status, output, report, args.contract)
                    require(result.returncode == 0, f"{name} exited {result.returncode}")
                    require(not status.get("host_failures"), status.get("host_failures"))
                    if args.media_memory:
                        require(not status["memory"]["misses"], status["memory"]["misses"])
                    if args.placement:
                        require(not status["placement"]["misses"], status["placement"]["misses"])
                    if name in meters:
                        expected = len(HOST_PROBE["CASES"]) if name == HOST else 1
                        require("measurement" in status and status["tests"]["passed"] == expected,
                                "Missing measurement or test verdict")
                else:
                    journey(bundle / "lince-headless", env, root, output)
            status["outcome"] = "pass"
        except Exception:
            status.update(outcome="fail", exception=traceback.format_exc())
            print(status["exception"], file=sys.stderr, flush=True)
        status["elapsed_ns"] = time.monotonic_ns() - started
        if name in meters:
            status["after"] = host_counters()
        report["runs"].append(status)
        (output / "report.json").write_text(json.dumps(report, indent=2))

    def drive(name, suite):
        stage(name, [bundle / "lince","drive","--host","null","--suite",suite,
                     "--report",output / (name + ".json"),"--limit","600"])
    # Keep the owner's mandatory case first even before a non-interface study.
    drive("protein", "protein")
    for program in ("lingua", "particle"):
        if program not in build["programs"]:
            continue
        if program == "lingua":
            design = Path("crates/laboratory/tests/fixtures/lingua")
            for operation in ("check", "fmt"):
                for record in ("Design.lingua", "24-Verification.lingua"):
                    stage(f"lingua-{operation}-{record}", [bundle / "lingua", operation, design / record])
        else:
            stage(program, [bundle / program])
    for name, meta in sorted(build["programs"].items()):
        if not name.startswith("test-"):
            continue
        flags = ["--test-threads=1"]
        if name == INTERFACE and desktop_meter:
            stage(name, [bundle / name, *flags, "--ignored", "--show-output", "--exact", desktop_meter])
            continue
        if name == HOST:
            if args.performance and name in meters:
                stage(name, [bundle / name, *flags, "--ignored", "--show-output",
                             "--exact", *HOST_PROBE["CASES"]])
            continue
        if name == DISPATCH:
            # Equivalence belongs to the whole regular pass. Measuring
            # this same executable requires a separate exclusive dispatch.
            if not args.performance:
                stage(name, [bundle / name, *flags])
            elif name in meters:
                stage(name, [bundle / name, *flags, "--ignored"])
            continue
        if name in MEASURE:
            if args.performance:
                stage(name, [bundle / name, *flags, "--ignored"])
            continue
        if name == CONTRACTS and args.contract and args.contract != "16":
            flags.append("g" + args.contract + "::")
        if meta["kind"] != "test":
            filters = {
                # AV owns camera grants and frame leases, in modules named by
                # the device or feed. None of the cases are called "geist".
                "av": [], "geist": [], "plan": [], "dynamics": ["areas", "articulation", "jointed"],
                "journal": ["delegation", "query", "context"], "kernel": ["master", "activity"],
                "store": ["karma"], "nucleus": ["geist", "karma::rule_field"],
                "workspace": ["scene", "behavior", "areas", "model::"],
                "stage": ["closing_the_focus"],
                "cell-services": FIOTE_CASES,
                "interface": ["geist", "commands::tests", "automation::tests", "verified_organ_tabs_reacquire",
                              "canvas_host::topology::behavior", "driver::suite", "driver::action_binding", "driver::bench_castle",
                              "driver::joint", "driver::observed_layer", "driver::sensor_lamp",
                              "driver::structure"],
            }
            # Several libraries expose their Geist entry points through an
            # integration target, without a namesake unit-test module.
            package = Path(meta["source"]).parts[1]
            if package in {"engine", "transport", "wire", "worker", "simulation",
                           "controls", "ecad", "content", "karma"} and not args.full:
                continue
            if args.full:
                for owner in ("engine", "content", "karma", "transport", "facade", "simulation",
                              "wire", "worker", "controls", "ecad", "nucleus"):
                    filters[owner] = []
                filters["workspace"].append("geist")
            flags += filters.get(package, ["geist"])
        if args.full and name.startswith(("test-laboratory-", "test-interface-")):
            flags += ["--include-ignored", "--show-output"]
        if args.full and name == "test-interface-lince_interface":
            # The functional cases run in the regular suite. Each resource
            # or wall-clock measurement has its own isolated invocation.
            flags += ["--skip", "isolated_placement_milestones", "--skip", "isolated_recorded_media_memory",
                      "--skip", "decode_and_drain_private_recording_child"]
        if args.full and name == "test-transport-transport":
            flags.append("--include-ignored")
        stage(name, [bundle / name, *flags])
    stage("upgrade", [sys.executable, "-IB", Path("crates/store/tests/geist_upgrade.py")])
    stage("provider", [sys.executable, "-IB", Path(__file__).with_name("geist_provider.py")])
    stage("worker", [sys.executable, "-IB", Path(__file__).with_name("geist_worker.py"), bundle / "lince"])
    stage("scheduler", [sys.executable, "-IB", Path(__file__).with_name("geist_worker.py"),
                        bundle / "lince-headless", "--scheduler"])
    stage("headless")
    drive("geist", "geist")
    if args.full:
        drive("interface", "all")
        if "lince" in build["programs"]:
            stage("study-restarts", [sys.executable, "-IB", Path(__file__).with_name("geist_studies.py"),
                                     bundle / "lince", "--output", output / "study-restarts.json",
                                     "--training", output / "training-labels.json"])
    measured = {r["case"] for r in report["runs"] if r["outcome"] == "pass"}
    if desktop_meter or (args.performance and (meters - {"test-laboratory-geist_seeds"})):
        report["measured_programs"] = sorted(meters & measured)
        report["hardware_budgets"] = "review the individual measured budgets on this host"
    if args.compare_matrix and (output / "matrix.json").is_file():
        report["comparison"] = compare_matrices(args.compare_matrix, output / "matrix.json")
    gaps = join_report(output, report)
    failed = [r["case"] for r in report["runs"] if r["outcome"] != "pass"]
    unknown = set(args.only).difference(r["case"] for r in report["runs"])
    require(not unknown, f"Unknown or unavailable cases {sorted(unknown)}")
    require(report["runs"] and not failed, f"Failed cases {failed}")
    if args.compare_matrix:
        require("comparison" in report, "Comparing matrices needs --full and test-laboratory-geist")
        require(not report["comparison"]["differences"], report["comparison"]["differences"])
    if args.full and not args.only:
        require(not gaps, f"Missing or unsuccessful integration cases {gaps}")
    print("Evidence", output / "report.json")


if __name__ == "__main__":
    main()
