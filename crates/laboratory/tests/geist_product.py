"""Run a revision's prebuilt Geist programs with no user profile or compiler.

Use --relocate once on a fresh bundle when the host lacks the build system's
dynamic linker. Use --full for withheld studies and the entire interface suite.
All effects and histories stay in a disposable Cell.
"""
import argparse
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


PLAN = "test-laboratory-geist_plan"
METERS = {"test-laboratory-geist_timing", "test-laboratory-geist_allocations"}
MEASURE = METERS | {"test-laboratory-geist_seeds"}
STAGES = [f"{n:02}" for n in range(1, 17)]
# Require real owner and integration cases independently of the extracted
# reference examples. Each name must resolve to one retained Rust verdict.
JOINS = {
    "01": ("native_index_pages_declared_operations_without_mounting_the_owner",
           "unrelated_extension_rechecks_target_and_handles_lost_acknowledgement"),
    "02": ("occupied_room_reopens_during_the_greeting",),
    "03": ("nested_area_controls_share_limits_and_real_body_readback_across_solvers",
           "root_area_and_drive_share_the_same_bound_with_or_without_named_fields",
           "root_spatial_loads_require_a_coupled_joint_unless_excluded",
           "swept_nested_areas_need_simultaneous_occupancy_and_a_fresh_decision"),
    "04": ("coupled_redesign_keeps_the_offset_hinge_zero_and_publishes_projected_rates",
           "rejected_contact_growth_preserves_the_running_world_and_pending_boundary"),
    "05": ("editable_native_board_round_trips_as_a_worker_candidate",
           "extraction_reports_both_reference_match_and_disagreement",
           "fastener_maps_a_numeric_face_through_the_tagged_request"),
    "06": ("local_and_scoped_fiote_run_the_same_saved_welcome_task_and_revision",
           "preparing_examples_requires_the_recording_grant_of_the_current_conversation"),
    "07": ("correcting_a_declined_action_keeps_the_receipt_and_original_owner",
           "supervised_checkpoint_survives_a_private_branch_round_trip",
           "reinforcement_checkpoint_survives_a_private_branch_round_trip"),
    "08": ("a_reviewed_start_owns_bounded_ticks_until_rule_revision_or_stop",
           "pinned_binding_round_trips_and_has_no_implicit_defaults",
           "typed_events_have_stable_identity_and_match_only_their_declared_sources",
           "geist_preview_requires_a_recorded_reply_and_never_changes_live_state",
           "karma_is_a_self_contained_wind_product_after_reopening"),
    "09": ("a_headless_rule_transfers_a_structured_provider_to_independent_new_owners",
           "private_bindings_follow_the_authenticated_person_across_browser_sessions",
           "review_rechecks_record_permission_after_the_writer_loses_access",
           "a_lost_worker_ack_is_inspected_before_the_next_distinct_block",
           "a_private_worker_pins_one_principal_and_cannot_act_as_its_cell"),
    "10": ("particle_forecast_matches_the_full_reference",
           "bell_predictions_never_replace_owner_contact_measurements"),
    "11": ("ten_thousand_items_stay_under_the_cap_and_one_edit_gives_a_delta",
           "a_context_continuation_cannot_cross_equal_epoch_branches"),
    "12": ("split_merge_and_reconnect_keep_the_selected_override",
           "desktop_shares_the_native_candidate_and_rechecks_generation_and_release"),
    "13": ("measured_selection_becomes_a_cut_with_a_mask_and_a_bidirectional_audit",
           "native_model_weighing_recovery_and_undo_share_one_publication"),
    "14": ("hillside_inventory_and_occupied_room_publish_at_one_generation",),
    "15": ("experiment_uses_site_material_and_only_keeps_authorized_commands",
           "breakaway_and_coasting_match_the_closed_form_sliding_block"),
    "16": ("integrated_studies_one_worker_binary",
           "guard_tracks_one_setting_and_uses_the_native_domain"),
}


def join_report(output, report):
    attempts = {}
    for run in report["runs"]:
        for case, verdict in run.get("cases", {}).items():
            attempts.setdefault(case.split("::")[-1], []).append(dict(
                program=run["case"], case=case, verdict=verdict, log_sha256=run["log_sha256"]))
    gaps = []
    joins = {}
    for stage in STAGES:
        joins[stage] = {}
        for required in JOINS[stage]:
            matches = attempts.get(required, [])
            joins[stage][required] = matches
            if len(matches) != 1 or matches[0]["verdict"] != "ok":
                gaps.append(required)
    report["stage_cases"] = joins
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
    if program == PLAN:
        for stage in ([selected] if selected and selected != "16" else STAGES):
            require(any(k.startswith("g" + stage + "::") and v == "ok" for k, v in outcomes),
                    "No passing reference case for stage " + stage)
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
    fields = ("fixture", "operation", "authority", "seed", "input_digest", "trace_digest",
              "trace_bytes", "steps", "reported_feasible", "measurements", "repeated_trace")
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
    return {"cpu": cpu, "logical_cores": os.cpu_count(), "cgroup_cpu": stats or None,
            "gpu": "unused in the headless decision loop", "clock": "monotonic"}


def prepare(programs, bundle, relocate):
    for relative, expected in programs["sha256"].items():
        path = bundle / relative
        require(path.resolve().is_relative_to(bundle), relative)
        require(digest(path) == expected, f"Binary hash mismatch for {relative}")
    if relocate:
        libraries = bundle / "lib"
        loader = libraries / "ld-linux-x86-64.so.2"
        require(loader.is_file(), "Missing test loader")
        for name in programs["programs"]:
            subprocess.run([str(loader), "--library-path", str(libraries),
                            str(bundle / "patchelf"), "--set-interpreter", str(loader),
                            "--force-rpath", "--set-rpath", str(libraries),
                            str(bundle / name)], check=True)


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


def control_record(send, artifact):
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
    require(float(before) == 0.25, before)
    actual = {"read": "/reads/current/0/quantity"}
    model = dict(artifact=artifact, inputs=[{"to-real": actual}], outputs=["choice"])
    score = {"read": "/model/choice"}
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
    ref = enable(draft)
    ticket = dict(binding=ref, ticket="correct")
    pending = send("invoke", **ticket)
    require(pending["status"] == "proposed" and readback(observation) == before, pending)
    expected = "0.375" if pending["decision"]["result"] < 0 else "0.625"
    accepted = send("review", accept=True, **ticket)
    require(accepted["status"] == "committed" and readback(observation) == expected, accepted)
    require(send("invoke", **ticket) == accepted, "Retry changed the accepted action")
    send("change", binding=ref, change="release")
    offline = send("replay", **ticket)
    require(offline["matches"] and not offline["external_calls"], offline)
    require(readback(observation) == expected, "Release or replay changed the native owner")
    return dict(before=before, after=expected, receipt=accepted)


def engineering(send, lab, output):
    """Select a native occurrence in this run and reopen the worker's new document."""
    board = json.loads(Path("crates/ecad/tests/fixtures/b43.json").read_text())
    instances = board["design"]["instances"]
    occurrence = sorted(instances, key=int)[0]
    revised = dict(instances[occurrence], label="Private trial")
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
    (output / "engineering.json").write_text(json.dumps([first, reopened], indent=2))


def native_index(send, coverage, output):
    """Reconcile the source pages independently of live client availability."""
    query = dict(inventory=coverage["inventory"], limit=128)
    identities = set()
    counts = {}
    routes = {}
    with (output / "native-operations.jsonl").open("x") as rows:
        while query:
            page = send("discover", owner="native", query=query)
            require(page["inventory"] == coverage["inventory"], "Inventory changed during paging")
            require(page["entries"], "Empty inventory page")
            for entry in page["entries"]:
                owner, family = entry["owner"], entry["family"]
                require(entry["key"] not in identities, "Duplicate source operation")
                require(coverage["families"][family]["owner"] == owner, "Operation changed owner")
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
    (output / "native-routes.json").write_text(json.dumps(routes, indent=2))


def journey(lince, env, directory, output):
    (directory / "cell").mkdir(mode=0o700)
    argv = [str(lince), "geist", "--directory", str(directory / "cell")]
    elapsed = []
    with (output / "headless.log").open("w") as log:
        with subprocess.Popen(argv + ["--stream"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=log, text=True, env=env) as process:
            def send(verb, **kwargs):
                before = time.monotonic_ns()
                process.stdin.write(json.dumps({"do": verb, **kwargs}) + "\n")
                process.stdin.flush()
                response = process.stdout.readline()
                require(response, "Cell closed. See headless.log")
                data = json.loads(response)
                elapsed.append((verb, time.monotonic_ns() - before))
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
                    require(trained["status"] == "Completed", trained)
                    require(send("model", task={"job": job["id"]})["artifact"], "No external artifact")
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
            finally:
                process.stdin.close()
                process.wait(timeout=60)
        require(process.returncode == 0, process.returncode)
        replay = subprocess.run(argv, env=env, text=True, input=json.dumps(
            {"do":"replay", "binding":key, "ticket":"first"}),
            stdout=subprocess.PIPE, stderr=log, check=True, timeout=60)
        answer = json.loads(replay.stdout)
        require(answer["matches"] and answer["external_calls"] == 0, answer)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--full", action="store_true")
    parser.add_argument("--performance", action="store_true",
                        help="Run the optimized training comparison and release meters from a measurement bundle")
    parser.add_argument("--relocate", action="store_true")
    parser.add_argument("--worker", type=Path,
                        help="Use another prebuilt Lince executable as the bounded study worker")
    parser.add_argument("--compare-matrix", type=Path,
                        help="Require the full trial traces to match another build of this revision")
    parser.add_argument("--revision")
    parser.add_argument("--only", action="append", default=[])
    parser.add_argument("--plan-stage", choices=STAGES,
                        help="Run the designated examples only. Stage 16 joins all stages.")
    args = parser.parse_args()
    if args.plan_stage:
        args.only.append(PLAN)
    bundle = args.bundle.resolve()
    output = args.output.resolve()
    require(output.is_relative_to(Path("target").resolve()), "Write evidence under target/")
    output.mkdir(mode=0o700, parents=True, exist_ok=True)
    require(not any(output.iterdir()), "Use a fresh evidence directory for each run")
    build = json.loads((bundle / "suite.json").read_text())
    if args.performance:
        require(MEASURE.issubset(build["programs"]), "Request the measurement programs when assembling the suite")
        for name in MEASURE:
            profile = build["programs"][name]["profile"]
            require(not profile["debug_assertions"] and profile["opt_level"] == "3",
                    f"Expected an optimized release meter for {name}")
    require(not args.revision or args.revision == build["revision"], "Wrong suite revision")
    prepare(build, bundle, args.relocate)
    worker = args.worker.resolve() if args.worker else bundle / "lince-laboratory-worker"
    report = {"revision":build["revision"], "machine":platform.platform(),
              "hardware_budgets":"unmeasured", "full":args.full, "runs":[],
              "suite_sha256":digest(bundle / "suite.json")}
    if args.worker:
        report["worker_sha256"] = digest(worker)
    def stage(name, argv=None):
        if args.only and name not in args.only:
            return
        print("Running", name, flush=True)
        started = time.monotonic_ns()
        status = {"case":name, "started_ns":time.time_ns()}
        try:
            # Unix socket names include the entire path. Keep temporary Cell
            # profiles short even when the evidence directory is deeply nested.
            with tempfile.TemporaryDirectory(prefix="geist-", dir="/tmp") as raw:
                root = Path(raw)
                env = scratch(root)
                if name in MEASURE:
                    measurement = output / (name + ".json")
                    env["LINCE_GEIST_MEASUREMENT"] = str(measurement)
                    status["before"] = host_counters()
                    status["build"] = build["programs"][name]
                if (bundle / "xkb").is_dir():
                    env["XKB_CONFIG_ROOT"] = str(bundle / "xkb")
                env["LINCE_GEIST_TEST_WORKER"] = str(worker)
                if "lince" in build["programs"]:
                    env["LINCE_MCP_TEST_BIN"] = str(bundle / "lince")
                if argv:
                    with (output / (name + ".log")).open("w") as log:
                        result = subprocess.run(argv, env=env, stdout=log, stderr=subprocess.STDOUT,
                                                timeout=7200 if args.full or name in MEASURE else 1800)
                    status["exit_code"] = result.returncode
                    if name in MEASURE and measurement.exists():
                        status["measurement"] = measurement.name
                        status["measurement_sha256"] = digest(measurement)
                    if name.startswith("test-"):
                        collect_tests(status, output, report, args.plan_stage)
                    require(result.returncode == 0, f"{name} exited {result.returncode}")
                    if name in MEASURE:
                        require("measurement" in status and status["tests"]["passed"] == 1,
                                "Missing measurement or test verdict")
                else:
                    journey(bundle / "lince-headless", env, root, output)
            status["outcome"] = "pass"
        except Exception:
            status.update(outcome="fail", exception=traceback.format_exc())
            print(status["exception"], file=sys.stderr, flush=True)
        status["elapsed_ns"] = time.monotonic_ns() - started
        if name in MEASURE:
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
            for operation in ("check", "fmt"):
                for plan in ("Geist.lingua", "geist"):
                    stage(f"lingua-{operation}-{plan}", [bundle / "lingua", operation,
                                                       Path("institute/trails") / plan])
        else:
            stage(program, [bundle / program])
    for name, meta in sorted(build["programs"].items()):
        if not name.startswith("test-"):
            continue
        flags = ["--test-threads=1"]
        if name in MEASURE:
            if args.performance:
                stage(name, [bundle / name, *flags, "--ignored"])
            continue
        if name == PLAN and args.plan_stage and args.plan_stage != "16":
            flags.append("g" + args.plan_stage + "::")
        if meta["kind"] != "test":
            filters = {
                "geist": [], "plan": [], "dynamics": ["areas", "articulation", "jointed"],
                "journal": ["delegation", "query", "context"], "kernel": ["master", "activity"],
                "store": ["karma"], "nucleus": ["geist", "karma::rule_field"],
                "workspace": ["scene", "behavior", "areas", "model::"],
                "interface": ["geist", "driver::suite", "driver::action_binding", "driver::bench_castle",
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
                                     bundle / "lince", "--output", output / "study-restarts.json"])
    measured = {r["case"] for r in report["runs"] if r["outcome"] == "pass"}
    if METERS.issubset(measured):
        report["hardware_budgets"] = "passed on recorded host"
    elif args.performance and any(r["case"] in METERS and r["outcome"] == "fail" for r in report["runs"]):
        report["hardware_budgets"] = "not confirmed on recorded host"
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
