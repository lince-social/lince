"""Reconcile owner implementations, retained cases and combined fixture paths.

Each declaration may have multiple call sites. A successful case elsewhere in
the suite is never a substitute for a missing route. Fixture evidence is
separate from live hardware, comparison across builds and user-sized scenes.
"""
from collections import defaultdict
from decimal import Decimal, InvalidOperation
import json
from pathlib import Path
import runpy


# Keep operation keys independent of Cell's generated declarations. Within
# each route every member, handler, case and program is required.
ROOT = "interface/src/driver/bench_castle/owner/"
LAB = "laboratory/src/geist/"
CELL = "cell/src/geist/"
GRAPH = "nucleus/src/geist/"
ROUTES = {}


def route(key, family, members, handler, functions, cases):
    if key in ROUTES or not (members and functions and cases):
        raise ValueError(f"Missing or duplicate join {key}")
    ROUTES[key] = (family, members.split(), handler, functions.split(), cases.split())


route("identity", "graph-sources", "event output", GRAPH + "graph.rs",
      "signature prepare validate decode",
      "canonical_binding_bytes reject_unbounded_routes "
      "drives_independent_native_contracts_and_records_exact_owner_receipts "
      "dynamic_owner_must_match_its_declaration_and_withdraw_under_live_identity "
      "graph_motion_and_media_have_independent_versioned_source_rows "
      "source_slots_reject_substitutions_duplicates_and_incompatible_clients "
      "desktop_templates_follow_live_placement_capabilities "
      "pinned_v1_and_v2_inputs_include_refused_layouts_and_hash_failures")
route("extension", "conversions", "real", GRAPH + "graph.rs", "prepare apply",
      "post_install_control_replays_timed_steps_through_a_new_headless_owner "
      "registered_action_accepts_button_rule_and_model_and_checks_its_units "
      "finite_width_and_choice_connections_are_explicit decimal_scale_is_applied_once_after_the_ratio "
      "unrelated_extension_rechecks_target_and_handles_lost_acknowledgement timed_conversions")
KERNEL_CASE = "kernel_forms_and_connections_work_without_a_mounted_desktop"
route("kernel", "laboratory-members", "form ports", CELL + "lab.rs", "read describe", KERNEL_CASE)
for family, members, method in [
        ("form-ops", "const input state add sub mul div neg lt le eq ne and or not select real", "form"),
        ("form-triggers", "start input timer", "form"),
        ("form-effects", "set emit arm cancel", "form"),
        ("port-conversions", "same scale node", "ports"),
        ("port-causality", "input output parameter", "form")]:
    route(family, family, members, LAB + "logic.rs", "describe " + method, KERNEL_CASE)
for family, members in [
        ("simulation", "action pair sync status quantity stop"),
        ("simulation-edits", "text property work"),
        ("simulation-reads", "simulation/proposal")]:
    route(family, family, members, "interface/src/geist/design/simulation.rs",
          "dispatch", "private_simulation_offers_worker_and_proposal_operations")
# These joins identify related fixtures. Per-member positive and refusal
# receipts remain separate in the coverage report, including for transfers.
for family, members in [
        ("organ", "add save replace"), ("castle", "add save delete refresh"),
        ("transfer-simulation", "promise balance group")]:
    route(family, family, members, "interface/src/geist/features.rs", "invoke",
          "review_captures_the_local_selection_and_library_entries")
route("placement", "placement", "join-room", "interface/src/canvas_host/topology/behavior.rs",
      "perform", "placement_dispatch_resolves_stable_room_and_anchor_ids")
route("mesh", "mesh", "colour uniform-scale-permille", "interface/src/canvas_host/topology/behavior.rs",
      "perform", "changing_an_instance_preserves_the_independent_mesh_property")
route("desk", "desk", "place-copy move place undo", "interface/src/geist/design/edits.rs",
      "invoke", "desk_rejects_an_edit_outside_delegation")
route("imported", "imported", "hide show place overlay", "interface/src/geist/design/edits.rs",
      "copy_edit", "imported_copy_edits_leave_the_source_pinned")
route("commands", "processors", "command", CELL + "graph.rs", "prepare_graph graph",
      "fresh_queries_resume_the_original_event_and_reuse_repeated_references "
      "manual_retry_reuses_its_result_and_equal_samples_remain_distinct "
      "malformed_numeric_output_is_not_zero_and_does_not_replace_a_good_sample "
      "geist_command_uses_stdin_keeps_private_output_out_of_history_and_checks_pins")
route("provider", "processors", "provider", CELL + "graph.rs", "graph exchange_node retire",
      "isolated_provider_sessions guarded_shared_call "
      "a_headless_rule_transfers_a_structured_provider_to_independent_new_owners "
      "structured_peer_gets_only_selected_channels_and_replay_is_offline "
      "cancellation_and_interruption_retire_provider_tickets_without_resending "
      "cancelling_a_fiote_turn_withdraws_the_pending_provider_and_ignores_its_late_action")
# The ordinary activation fixture is a positive case for Content only.
# Separately require the mounted private panel to refuse delegation.
route("fiote-authority", "controls", "activate", "interface/src/geist/control.rs",
      "catalog resolve invoke", "private_fiote_tokens_decisions_and_confirmations_deny_even_stale_controls")
route("karma", "karma-actions", "decide start stop", "engine/src/geist.rs",
      "behavior_permission requires_behavior_review",
      "saved_rule_carries_exact_input_into_signal_and_second_rule_once "
      "conversation_invokes_the_real_owner_but_cannot_rewrite_a_karma_grant "
      "a_reviewed_start_owns_bounded_ticks_until_rule_revision_or_stop")
route("record", "engine", "set-quantity-exact", CELL + "owners.rs", "action act observation",
      "native_query_to_exact_change_is_reviewable_replayable_and_idempotent "
      "review_rechecks_record_permission_after_the_writer_loses_access")
route("group", "bench", "bench/group", ROOT + "group.rs", "resolve matches",
      "protein_group_reselects_on_review_and_refuses_caller_supplied_members "
      "nested_live_group_deduplicates_rejects_cycles_and_fails_as_a_unit")
route("area", "experiments", "area", LAB + "runtime/area/lift.rs",
      "advance_recorded update_scoped ask answer",
      "scoped_member_renewal_retires_only_the_affected_and_ranked_replies "
      "reserved_boundary_matches_checked_and_restores_earlier_receiver")
route("events", "desktop-events", "activated", "interface/src/geist/events.rs", "read emit gesture",
      "mounted_event_is_one_decision recover_only_unapplied "
      "replacement_with_an_identical_guard_cannot_adopt_or_release_old_work")
route("media", "media", "media/start media/show media/hide media/stop", "interface/src/geist/media.rs",
      "describe event read invoke", "each_audio_edge_runs_one_saved_karma_rule_even_without_a_display "
      "operator_grant_binds_private_photo_to_fixed_settings an_attached_camera_allows_only_one_silent_view "
      "processed_feed_preserves_five_ordered_pulses_under_preview_pressure "
      "slow_preview_cannot_pin_the_ordered_reserve")
route("read-rail", "desktop-reads", "bench/position", ROOT + "rail.rs", "position attach",
      "carriage_crossings rail_owner_has_no_placement_fallback_or_stale_drive_authority")
route("drive", "bench", "bench/target", ROOT + "rail.rs", "target receipt",
      "rotated_prismatic_rail_tracks_one_occurrence_and_reports_blocked_travel "
      "named_drive_uses_physical_ports_and_release_stops_paused_playback "
      "explicit_feedback_drive_reaches_the_target_without_a_pose_write")
route("units", "bench", "bench/preview bench/target bench/motion bench/group", GRAPH + "mechanics.rs",
      "validate", "motion_units_follow_the_mounted_axis_and_refuse_address_and_domain_swaps "
      "named_drive_uses_physical_ports_and_release_stops_paused_playback")
route("mapped", "bench", "bench/preview bench/keep bench/release bench/undo",
      ROOT + "preview.rs", "browse inspect prepare playback keep",
      "named_drive_uses_physical_ports_and_release_stops_paused_playback "
      "desktop_shares_the_native_candidate_and_rechecks_generation_and_release")
route("chair", "motions", "move_object add_momentum", LAB + "control/scene/motion/action.rs",
      "validate_cue submit cancel step contact",
      "three_straight_legs_keep_positive_turn_and_stop_at_rest_across_cycles "
      "impulse_at_com_is_once_even_when_the_default_lever_is_offset "
      "final_utterance_score_requires_identity_grant_and_deadline")
route("redesign", "bench", "bench/motion", ROOT + "preview.rs", "prepare keep",
      "coupled_redesign_keeps_the_offset_hinge_zero_and_publishes_projected_rates "
      "rejected_contact_growth_preserves_the_running_world_and_pending_boundary "
      "narrow_a_running_redesign_before_the_worker_delivers_then_cancel_the_replacement")
route("wind", "model", "OfflineRule", CELL + "lab.rs", "model check",
      "gusts_drive_four_candidates_and_a_stopped_clock_fails "
      "wind_permission_method_product_and_step_limits_are_independent "
      "offline_rule_lists_its_verified_dependencies_and_refuses_altered_precision "
      "karma_is_a_self_contained_wind_product_after_reopening")
route("engineering", "engineering", "board die", LAB + "engineering/process.rs",
      "extract solve board", "assembly_keeps_the_actual_layout_and_fails_a_severed_sheet "
      "editable_native_board_round_trips_as_a_worker_candidate "
      "extraction_reports_both_reference_match_and_disagreement")
route("training", "model", "Campaign Transfer Settling EvaluateSettling", CELL + "lab.rs",
      "model command apply", "registered_worker_learns_restarts_exports_and_replays_on_the_same_mapping "
      "saved_behavior_reuses_training_coordinates_and_bounds_the_decoded_proposal "
      "common_starts_one_exam_and_portable_frozen_candidate "
      "independently_fitted_onnx_matches_workers_decoding_masks_and_offline_reload "
      "imported_graph_is_validated_and_attachments_cannot_exchange_tickets "
      "service_and_local_controllers_share_reversible_per_feature_history")
route("settle", "jobs", "CreateSettling", CELL + "lab/training.rs", "train training",
      "text_is_payload_only_and_missing_input_is_not_zero "
      "settling_checkpoints_preserve_optimizer_and_withhold_the_exam "
      "settling_selection_runs_both_routes_and_reloads_on_each_seed")
route("prediction", "jobs", "Forecast CreateForecastLog CaptureForecast", CELL + "lab/training.rs",
      "train training", "particle_forecast_matches_the_full_reference "
      "predictor_uses_applied_values_and_refuses_stale_or_missing_event_inputs "
      "bell_predictions_never_replace_owner_contact_measurements "
      "measured_inputs_use_applied_levels_and_observation_identity")
route("context", "site", "InspectPart", CELL + "lab/sites.rs", "site review",
      "authorized_projection_is_bounded_and_continuations_are_bound_to_the_read "
      "ten_thousand_items_stay_under_the_cap_and_one_edit_gives_a_delta")
route("regions", "site-edits", "grant revoke region", CELL + "lab/sites.rs", "site",
      "sealed_regions_bind_the_query_head_principal_expiry_and_revocation")
route("capture", "site", "Promote Observe ReconcileCapture FromSurvey", CELL + "lab/sites.rs", "site review",
      "capture_review_binds_a_promoted_tree_through_construction_and_offline_export "
      "split_merge_and_reconnect_keep_the_selected_override "
      "measured_selection_becomes_a_cut_with_a_mask_and_a_bidirectional_audit "
      "captured_occurrence_moves_in_native_coordinates_and_undo_preserves_the_slot")
route("inventory", "site", "Reserve Post Audit", CELL + "lab/sites.rs", "site review",
      "corrections_preserve_prior_receipts_and_never_consume_a_hold_twice "
      "native_model_weighing_recovery_and_undo_share_one_publication "
      "recovery_has_one_visible_decision")
route("plan", "site", "Plan Replan Rank", CELL + "lab/sites.rs", "site review",
      "ranker_is_advisory_and_rejects_stale_revisions "
      "replan_reuses_only_valid_calculations_and_matches_clean_replay "
      "hillside_inventory_and_occupied_room_publish_at_one_generation")
route("author", "engineering", "experiment", LAB + "engineering/document.rs", "evaluate apply",
      "local_and_scoped_fiote_run_the_same_saved_welcome_task_and_revision "
      "sealed_experiment_rejects_wrong_digest_duplicate_fields_and_stale_authority "
      "registered_scenario_worker_seals_the_offer_and_its_replay")
route("visit", "experiments", "signals", LAB + "scenarios/study.rs", "evaluate",
      "occupied_room_reopens_during_the_greeting "
      "visit_from_a_real_child_is_repeatable_after_reopen_and_relaunch")
route("crossing", "area-events", "entered left", "interface/src/geist/area.rs",
      "install crossing read", "only_committed_crossings_reach_the_current_occupant")
route("occupant", "desktop-reads", "area-event", "interface/src/geist/area.rs",
      "install crossing read", "only_committed_crossings_reach_the_current_occupant")
route("occupied", "site", "Build Reserve Post Audit", LAB + "site/project/publication/occupied.rs",
      "occupied review_occupied keep load_occupied",
      "captured_site_through_a_fresh_occupied_branch_and_authorized_undo")
route("design", "design", "preview keep project undo", "interface/src/geist/design/occupied.rs",
      "occupied_args scope_occupied occupied visit keep",
      "occupied_review_has_a_separate_authorized_visit")
route("regional", "experiments", "drawing transfer trace", LAB + "scenarios/portable.rs",
      "resolve bind run score", "experiment_uses_site_material_and_only_keeps_authorized_commands "
      "authored_pair_survives_codec_and_exports_the_exact_controller")
route("scenarios", "experiments", "crossing contact repair", LAB + "scenarios/study.rs", "evaluate",
      "private_applications_roundtrip_without_a_provider "
      "repair_search_sees_only_nominal_pushes_and_prefers_stability_reserve "
      "contact_reversal_measures_the_hidden_maximum_and_opposing_work")
route("release", "lifetimes", "sequence", GRAPH + "installation.rs", "validate_owners",
      "shared_owner_reports_passive_checked_and_prepared_traces_without_wall_claims "
      "equal_dispatch_outputs_and_release "
      "shared_boundary_rolls_back_memory_and_yields_to_manual_control "
      "integrated_studies_one_worker_binary")

# Map each step of the combined run separately so a replay cannot close a
# missing planning step. Repeated steps depend on the same case identities.
JOURNEYS = {
    "A": ("identity extension commands provider fiote-authority karma record group area crossing occupant events media "
          "read-rail drive mapped units visit kernel form-ops form-triggers form-effects port-conversions "
          "port-causality organ castle transfer-simulation placement mesh"),
    "B": "context redesign engineering wind simulation simulation-edits simulation-reads",
    "C": "provider training settle prediction wind",
    "D": "context capture inventory regions",
    "E": "plan visit chair regional scenarios design desk imported",
    "F1": "author plan capture context regions provider occupied design",
    "F2": "visit plan area crossing occupant group training occupied",
    "F3": "visit events release record occupied mapped",
    "F4": "wind training prediction chair scenarios regional provider",
    "F5": "inventory plan capture group events occupied",
    "F6": "record provider release identity extension karma occupied design",
}
SUPPORT = ("protein", "headless", "provider", "worker", "scheduler", "upgrade",
           "geist", "interface", "study-restarts", "test-laboratory-geist_contracts",
           "test-cell-geist_coverage", "test-interface-geist_fixtures", "test-interface-lince_interface",
           "test-engine-command_queries")
ARTIFACTS = ("engineering.json", "private-experiment.json", "membership.json",
             "fixture-trace.json", "correction.json", "job.json", "record.json", "external-deployment.json", "matrix.json",
             "study-restarts.json", "protein.json", "geist.json", "interface.json",
             "hillside-users.json", "occupied-journey.json", "coverage-cases.jsonl", "coverage-cases.contracts.json",
             "coverage-cases.failures.json", "desktop-cases.json")
LIFECYCLE = {
    CELL+"owners.rs": "describe discover read offer check apply release",
    CELL+"subscription.rs": "resolve projection",
    CELL+"decisions.rs": "preview invoke review refuse dispatch commit reconcile replay",
    CELL+"archive.rs": "save history reserve record",
    CELL+"activation.rs": "arm supervise run_schedule",
}


def external_deployment(row):
    """Join the external job, imported policy and two reviewed writes to one native Record."""
    try:
        job, trainer = row["training"], row["trainer"]
        applied, restored = row["receipt"], row["rollback"]
        binding = applied["binding"]
        subject = applied["reads"]["current"][0]["uid"]

        def write(trace, before, after):
            call, reviewed = trace["decision"]["actions"][0]
            return (trace["status"] == "committed" and reviewed is True
                    and len(trace["effects"]) == len(trace["decision"]["actions"]) == 1
                    and trace["reads"]["current"][0]["quantity"] == before
                    and call["owner"] == "engine" and call["member"] == "set-quantity-exact"
                    and call["subject"] == subject and call["args"]["amount"] == after)

        denials = {"missing":"Missing input x0", "shape":"Invalid input x0",
                   "approval":"Approval expired", "inert":"Binding inactive",
                   "declined":"already decided", "duplicate":"already decided",
                   "withdrawn":"Proposal withdrawn", "released":"Binding inactive"}
        return (job["id"] == row["job"] and job["method"] == "Provider"
                and job["status"] == "Completed" and 0 < job["epoch"] <= job["epochs"]
                and trainer["id"] == "geist.example.python" and trainer["revision"]
                and row["imported"] == row["artifact"] and len(row["artifact"]) == 64
                and row["card"].startswith(row["artifact"] + "/")
                and row["compatibility"] == "same-interface" and row["period_ns"] == 1_000_000
                and row["cache_hits"] == [False, True]
                and row["mismatch"]["unit"] and row["mismatch"]["period"]
                and all(reason in row["refusals"][key] for key, reason in denials.items())
                and all(isinstance(row[k], str) and Decimal(row[k]).is_finite()
                        for k in ("before", "restored", "after"))
                and Decimal(row["before"]) == Decimal(row["restored"]) != Decimal(row["after"])
                and write(applied, row["before"], row["after"])
                and write(restored, row["after"], row["before"])
                and row["released"]["binding"] == binding and row["released"]["status"] == "released"
                and restored["binding"] == dict(binding, revision=binding["revision"] + 1)
                and row["replay"] == {"binding":binding, "ticket":applied["ticket"]}
                and row["offline_replay"] is True and row["external_calls"] == 0)
    except (KeyError, IndexError, TypeError, AttributeError, InvalidOperation):
        return False


def mounted_handoff(users, trial):
    """Join the editor receipts to the plan recovered and replayed by both schedules."""
    def digest(value):
        return (isinstance(value, list) and len(value) == 32 and any(value)
                and all(type(b) is int and 0 <= b < 256 for b in value))

    try:
        routes = ["fiote", "direct", "expert"]
        kept = trial["mounted"]
        proof = kept["continuation"]
        evidence = users[0]["evidence"]
        if ([u["route"] for u in users] != routes
                or [u["provider_requests"] for u in users] != [1, 0, 0]
                or len({u["synthetic_operator"] for u in users}) != len(routes)
                or len(kept["receipts"]) != len(routes) or len(trial["schedules"]) != 2
                or [s["workers"] for s in trial["schedules"]] != [1, 2]
                or not all(digest(proof[k]) for k in ("study", "source", "capture", "choice", "ledger"))
                or proof["capture"] != trial["source_digest"]
                or proof["calibration"] != trial["calibration"]
                or proof["calibration"] != evidence["calibration"]
                or proof["grant"] != evidence["survey_grant"]
                or proof["index"] != evidence["index"]
                or not 0 <= proof["index"] < evidence["alternatives"]
                or proof != evidence["continuation"] or trial["idle"] is not True):
            return False
        for user, receipt in zip(users, kept["receipts"], strict=True):
            if (user["evidence"] != evidence or not digest(user["head"])
                    or receipt != dict(route=user["route"], head=user["head"],
                                       actor=evidence["owner"], task=evidence["task"],
                                       source=evidence["source"])):
                return False
        for schedule in trial["schedules"]:
            owner = schedule["owner"]
            if owner["continuation"] != proof or any(
                    owner[key] != schedule["exported"][key] for key in ("head", "reply", "places")):
                return False
        return True
    except (KeyError, IndexError, TypeError, ValueError):
        return False


def reconcile(output, report, evidence):
    def load(name):
        path = output / name
        return json.loads(path.read_text()) if path.is_file() and path.stat().st_size else {}

    def contains(mapping, name, required):
        return set(required).issubset(mapping.get(name, []))

    routes = load("native-routes.json")
    links = load("native-links.json")
    lifecycle = links.get("lifecycle", {})
    cases = links.get("case_sources", {})
    declarations = defaultdict(list)
    path = output / "native-operations.jsonl"
    if path.is_file():
        for line in path.read_text().splitlines():
            entry = json.loads(line)
            declarations[entry["family"], entry["declaration"]].append(entry)
    outcomes = {e["case"]: e for e in evidence}
    programs = {run["case"]: run for run in report["runs"]}
    restricted = bool(report["only"]) or not report["full"]
    missing = []
    if restricted:
        missing.append("filtered run")
    if len(programs) != len(report["runs"]):
        missing.append("duplicate program")
    for name in SUPPORT:
        if programs.get(name, {}).get("outcome") != "pass":
            missing.append("program/" + name)
    for filename in ARTIFACTS:
        path = output / filename
        if not path.is_file() or not path.stat().st_size:
            missing.append("artifact/" + filename)
    if not external_deployment(load("external-deployment.json")):
        missing.append("deployment/external-training-and-rollback")
    for name, expected in LIFECYCLE.items():
        if not contains(lifecycle, name, expected.split()):
            missing.append("lifecycle/" + name)
    # A skipped native case must stay visible even when the driver returned
    # success. Require the actual restart pairs, including offline evidence.
    restarts = load("study-restarts.json")
    restart_names = {row["case"] for row in restarts.get("cases", [])
                     if row["passed"] and row["steps_run"] == row["steps_total"] > 0}
    for study in "visit hillside furnished bridge clock rain wind chair communicate karma imported predict bell".split():
        for prefix in ("extended", "restarted"):
            key = "geist_" + prefix + "_" + study
            if key not in restart_names:
                missing.append("restart/" + key)
    for name in ("protein", "geist", "interface"):
        driver = load(name + ".json")
        rows = driver.get("cases", [])
        if not rows or driver.get("passed") != len(rows) or not all(
                r["passed"] and r["steps_run"] == r["steps_total"] > 0 for r in rows):
            missing.append("driver/" + name)
        if name == "protein" and rows and rows[0]["case"] != "protein_area_filter_visible_and_selectable":
            missing.append("driver/first-protein-case")
    # A registered case also pins its owning crate and the program which must
    # supply it. Integration binaries cannot borrow a similarly named unit test.
    sources = defaultdict(list)
    for file, names in cases.items():
        for name in names:
            sources[name].append(file)
    verdicts = {}
    reverse = defaultdict(list)
    revision = report["revision"]
    with (output / "implementation-cases.jsonl").open("w") as sink:
        for key, (family, members, handler, functions, expected) in ROUTES.items():
            route = routes.get(family, {})
            gaps = []
            if not route.get("source") or not contains(route.get("handlers", {}), handler, functions):
                gaps.append("handler/" + handler)
            case_rows = []
            for case in expected:
                outcome = outcomes.get(case, {})
                attempts = outcome.get("attempts", [])
                if not outcome.get("fixture_confirmed") or len(attempts) != 1:
                    gaps.append("case/" + case)
                elif not attempts[0]["source"]:
                    gaps.append("program-source/" + case)
                elif case in sources:
                    source = attempts[0]["source"]
                    for file in sources[case]:
                        crate, kind, tail = file.split("/", 2)
                        if kind == "src":
                            required = f"crates/{crate}/src/"
                        else:
                            target = tail.split("/", 1)[0].removesuffix(".rs")
                            if crate == "laboratory" and tail == "learning/externally_fitted.rs":
                                target = "geist_learning"
                            if crate == "cell" and tail in {
                                    "geist/declarations.rs", "geist/fiote_turn.rs",
                                    "geist/room.rs", "geist/transfer.rs"}:
                                target = "geist_karma"
                                module = tail.split("/")[-1].removesuffix(".rs")
                                if (attempts[0]["program"] != "test-cell-geist_karma"
                                        or attempts[0]["case"] != module + "::" + case):
                                    gaps.append("mismatched-harness/" + case)
                            required = f"crates/{crate}/tests/{target}.rs"
                        if not source.startswith(required):
                            gaps.append("mismatched-source/" + case)
                case_rows.append({"case": case, "stage": outcome.get("stage"),
                                  "observed": outcome.get("observed", "missing"),
                                  "location": sources.get(case, []), "attempts": attempts})
            for member in members:
                entries = declarations[family, member]
                if len(entries) != 1 or entries[0]["owner"] != route.get("owner") or entries[0]["version"] != 1:
                    gaps.append("declaration/" + family + "/" + member)
                else:
                    reverse[entries[0]["key"]].append(key)
            verdicts[key] = gaps
            for member in members:
                entries = declarations[family, member]
                entry = entries[0] if len(entries) == 1 else {}
                contract = entry.get("contract", {})
                record = dict(revision=revision, fixture=key, operation=member,
                              operation_version=entry.get("version"), identity=entry.get("key"),
                              owner=route.get("owner"), family=family, declaration=route.get("source"),
                              handler=handler, functions=functions, authority=contract.get("authority"),
                              reference=contract.get("reference"), mode="simulated fixture",
                              expected="one successful verdict per required case",
                              tolerance="exact", cases=case_rows, gaps=gaps,
                              fixture_cases="unconfirmed" if gaps else "passed",
                              target_scene="unmeasured", hardware="unmeasured")
                sink.write(json.dumps(record) + "\n")
    # An operation without a specific mapping remains an explicit gap even
    # if its sibling shares the same handler and was exercised successfully.
    validations = defaultdict(list)
    coverage = load("coverage.json")
    # The attached owner and the standalone Cell both have to pass. A
    # successful queue or lifecycle receipt is no substitute for proving
    # that the same operation can be discovered from the headless client.
    desktop = load("desktop-cases.json")
    connected = desktop.get("coverage", {})
    desktop_case = "attached_desktop_reports_only_observed_native_receipts"
    desktop_test = programs.get("test-interface-lince_interface", {})
    attached_ok = (desktop_test.get("outcome") == "pass"
                   and desktop.get("failures") == []
                   and desktop_test.get("cases", {}).get("geist::coverage_tests::" + desktop_case) == "ok"
                   and outcomes.get(desktop_case, {}).get("fixture_confirmed") is True
                   and desktop_case in cases.get("interface/src/geist/coverage_tests.rs", [])
                   and connected.get("inventory") == coverage.get("inventory")
                   and connected.get("implementation", {}).get("revision") == revision
                   and connected.get("declared") == coverage.get("declared")
                   and all(connected.get("deployments", {}).get(name) == "available"
                           for name in ("desktop", "design")))
    mounted = defaultdict(list)
    for row in desktop.get("cases", []):
        mounted[row["key"]].append(row)
    if not attached_ok or not mounted:
        missing.append("desktop/missing-attached-owner-verdict")
    report["attached_native"] = dict(verified=attached_ok, revision=revision, file="desktop-cases.json",
                                     inventory=connected.get("inventory"), gaps=desktop.get("gaps", []))
    failed_groups = load("coverage-cases.failures.json")
    if failed_groups != []:
        missing.append("native/failed-or-unreported-owner-groups")
    path = output / "coverage-cases.jsonl"
    if path.is_file():
        for line in path.read_text().splitlines():
            row = json.loads(line)
            validations[row["key"]].append(row)
    extra = set(validations).difference(row["key"] for family in declarations.values() for row in family)
    missing.extend("unknown-coverage/" + key for key in sorted(extra))
    def uses_mounted_driver(row):
        scene = (row["family"] in {"scene", "scene-operations"} or
                 row["family"] == "canvas" and row["declaration"] == "scene")
        return row["owner"] in {"desktop", "design"} or row["owner"] == "engine" and scene
    extra = set(mounted).difference(row["key"] for family in declarations.values() for row in family
                                    if uses_mounted_driver(row))
    missing.extend("unknown-attached-coverage/" + key for key in sorted(extra))
    totals = defaultdict(lambda: defaultdict(int))
    uncovered = 0
    with (output / "operation-evidence.jsonl").open("w") as sink:
        for entries in declarations.values():
            for entry in entries:
                fixtures = reverse.get(entry["key"], [])
                rows = validations.get(entry["key"], [])
                proof = rows[0] if len(rows) == 1 else {}
                exact = (proof.get("inventory") == coverage.get("inventory")
                         and proof.get("member") == entry["declaration"]
                         and proof.get("family") == entry["family"]
                         and proof.get("cases") == entry["expected_cases"]
                         and failed_groups == []
                         and programs.get("test-cell-geist_coverage", {}).get("outcome") == "pass"
                         and all(proof.get("contract", {}).get(k) is True for k in ("positive", "refusal")))
                if uses_mounted_driver(entry):
                    exact = exact and entry["expected_cases"]["driver"] == (
                        "interface/src/geist/coverage_tests.rs::" + desktop_case)
                    rows = mounted.get(entry["key"], [])
                    if len(rows) > 1:
                        missing.append("duplicate-attached-coverage/" + entry["key"])
                    if len(rows) == 1 and attached_ok:
                        proof = rows[0]
                        exact = (exact and proof.get("inventory") == coverage.get("inventory")
                                 and proof.get("family") == entry["family"]
                                 and proof.get("member") == entry["declaration"]
                                 and proof.get("cases") == entry["expected_cases"])
                    else:
                        proof = {"gap": "Missing attached desktop case"}
                receipt = proof.get("owner", {}).get("evidence")
                direct = (exact and proof.get("gap") is None and isinstance(receipt, dict)
                          and isinstance(receipt.get("refusal"), str) and bool(receipt["refusal"].strip())
                          and all(proof["owner"].get(k) is True for k in ("positive", "refusal")))
                if not exact:
                    missing.append("coverage/" + entry["key"])
                if not direct:
                    uncovered += 1
                status = ("owner exercised" if direct else "missing contract" if not exact
                          else "unmapped" if not fixtures else "unconfirmed"
                          if any(verdicts[f] for f in fixtures) else "related cases passed")
                if direct and receipt.get("kind") == "operator proposal":
                    status = "reviewed and declined without application"
                elif direct and receipt.get("queued") is True:
                    status = "owner outbox observed"
                totals[entry["owner"]][status] += 1
                sink.write(json.dumps(dict(revision=revision, identity=entry["key"],
                    owner=entry["owner"], operation=entry["declaration"], family=entry["family"],
                    version=entry["version"], fixtures=fixtures, status=status,
                    direct_positive_and_negative=direct, source_routes=entry.get("routes"),
                    deployments=entry.get("deployments"), observations=proof.get("owner"),
                    gap=proof.get("gap"), target_scene="unmeasured")) + "\n")
    journeys = {}
    gaps = []
    for name, required in JOURNEYS.items():
        paths = required.split()
        problems = {p: verdicts[p] for p in paths if verdicts[p]}
        journeys[name] = dict(paths=paths, gaps=problems,
                              fixture_cases="unconfirmed" if problems or restricted else "passed")
        gaps.extend(name + "/" + p for p in problems)
    for name in set(ROUTES).difference(p for row in JOURNEYS.values() for p in row.split()):
        missing.append("unassigned-route/" + name)
    matrix = load("matrix.json")
    summary = []
    for trial in matrix.get("trials", []):
        for observation in trial["measurements"]:
            value = observation["observed"]
            expected = observation["expected"]
            delta = abs(value - expected) if value is not None else None
            summary.append(dict(observation, mode=trial["mode"], operation=trial["operation"],
                fixture=trial["fixture"], revision=revision, authority=trial["authority"],
                elapsed_ms=trial["elapsed_ms"], trace_digest=trial["trace_digest"],
                absolute_difference=delta, relative_difference=delta / abs(expected)
                if delta is not None and expected else None))
    with (output / "physical-comparisons.jsonl").open("w") as sink:
        for item in summary:
            sink.write(json.dumps(item) + "\n")
    if not summary or matrix.get("implementation_revision") != revision:
        missing.append("matrix/revision-or-observations")
    report["journeys"] = journeys
    report["operations"] = totals
    continuous = load("occupied-journey.json")
    outstanding = ["target scene and isolated timing"]
    joined = mounted_handoff(load("hillside-users.json"), continuous)
    if not joined:
        missing.append("mounted-hillside/occupied-journey")
        outstanding.append("mounted plan, authority or recovered choice not reconciled")
    if not continuous or continuous.get("revision") != revision or verdicts.get("occupied"):
        outstanding.append("same site across worker schedules and journal recovery")
    if uncovered or not declarations:
        outstanding.append("per-operation positive and refusal traces")
    if gaps or missing:
        outstanding.append("incomplete owner paths")
    scores = runpy.run_path(str(Path(__file__).with_name("geist_scores.py")))["assess"](matrix) if summary else {}
    if not scores.get("complete"):
        missing.append("matrix/unchecked-outcomes")
        outstanding.append("missing or unexplained measurements")
    if "comparison" not in report or report["comparison"]["differences"]:
        outstanding.append("cross-profile agreement")
    report["combined"] = dict(
        revision=revision, suite_sha256=report["suite_sha256"], mode="selected production cases",
        paths=list(journeys), programs=SUPPORT, missing=missing, route_gaps=gaps,
        fixture_cases="unconfirmed" if (gaps or missing or any(
            not e["fixture_confirmed"] for e in evidence) or any(
            run["outcome"] != "pass" for run in report["runs"])) else "passed",
        observations=len(summary), measurement_counts=report.get("measurements", {}).get("comparisons"),
        largest_by_unit={u:max((m["absolute_difference"] for m in summary
                               if m["unit"] == u and m["absolute_difference"] is not None), default=None)
                         for u in {m["unit"] for m in summary}},
        cross_build=report.get("comparison", "unmeasured"), hardware="unmeasured",
        continuous="occupied-journey.json" if continuous else None, missing_owner_trials=uncovered,
        mounted_handoff=joined, study_assessment=scores,
        full_F="open" if outstanding else "passed", outstanding=outstanding)
    return missing + gaps
