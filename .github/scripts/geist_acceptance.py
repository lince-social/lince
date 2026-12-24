"""Bind CI archives, trial reports and cross-profile evidence to one dispatch.

This script never compiles or runs a study. Execute it in the Actions checkout.
The product runner owns the individual cases and their comparison tolerances.
"""
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import sys
import tarfile
import tomllib


ROOT = Path("target").resolve()
METERS = {"geist_timing", "geist_allocations", "geist_seeds", "geist_host"}
SEED = "test-laboratory-geist_seeds"
TRIAL = "test-laboratory-geist"
STAGES = [f"{i:02}" for i in range(1, 17)]
LANES = ("regular", "seeds", "optimized", "desktop")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def load(path):
    return json.loads(path.read_bytes())


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def output(key, value):
    with open(os.environ["GITHUB_OUTPUT"], "a") as stream:
        print(f"{key}={value}", file=stream)


def summary(text):
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as stream:
        print(text, file=stream)


def location(name):
    path = Path(name).resolve()
    require(path.is_relative_to(ROOT) and path != ROOT, f"Expected a path under target/: {path}")
    return path


def files(folder):
    result = {}
    for item in sorted(folder.rglob("*")):
        require(not item.is_symlink(), f"Unexpected symlink {item}")
        if item.is_file():
            result[item.relative_to(folder).as_posix()] = digest(item)
    return result


def targets():
    # The contract tests and new owner-side integration programs enter the same
    # unfiltered pass. The meters belong exclusively to optimized builds.
    programs = [p for p in sorted(Path("crates").glob("*/tests/*geist*.rs"))
                if p.stem not in METERS]
    # Command routing is a legacy entry point into the same dispatch path.
    programs.append(Path("crates/engine/tests/command_queries.rs"))
    return programs


def cargo_arguments(packages):
    selected = set(packages)
    names = {"karma_preview", "karma_occurrence", "workspace_definition_import"}
    for test in targets():
        owner = tomllib.loads((test.parents[1] / "Cargo.toml").read_text())["package"]["name"]
        if owner not in selected:
            print("-p", owner, sep="\n")
            selected.add(owner)
        names.add(test.stem)
    require("geist_contracts" in names, "Missing Geist contract tests")
    for name in sorted(names):
        print("--test", name, sep="\n")


def identity():
    revision = os.environ["GITHUB_SHA"]
    require(re.fullmatch("[a-f0-9]{40}", revision), "Missing commit")
    return {"revision": revision, "run": os.environ["GITHUB_RUN_ID"],
            "attempt": os.environ["GITHUB_RUN_ATTEMPT"]}


def verify_suite(folder, flavor):
    suite = load(folder / "suite.json")
    require(suite["revision"] == identity()["revision"], "Wrong suite revision")
    hashes = files(folder)
    manifest_hash = hashes.pop("suite.json")
    require(hashes == suite["sha256"], "Suite files differ from the hashed manifest")
    programs = suite["programs"]
    required = {TRIAL, "lince-laboratory-worker", "test-laboratory-geist_learning"}
    if flavor == "regular":
        required.update({"lince", "lince-headless", "particle", "lingua",
                         "test-laboratory-geist_contracts", "test-laboratory-geist_project",
                         "test-laboratory-geist_control"})
        required.update(f"test-{p.parts[1]}-{p.stem}" for p in targets())
    elif flavor == "release":
        required.update("test-laboratory-" + t for t in METERS)
        required.add("test-cell-geist_dispatch")
    else:
        raise ValueError("Unknown bundle")
    require(not required.difference(programs), f"Missing programs {sorted(required.difference(programs))}")
    for name, program in programs.items():
        require(Path(name).name == name and name in hashes and os.access(folder / name, os.X_OK),
                f"Not a verified executable: {name}")
        optimized = (flavor == "release" or name == "lince-laboratory-worker-release"
                     or name in {"test-laboratory-" + t for t in METERS})
        profile = program["profile"]
        if optimized:
            require(profile["opt_level"] == "3" and not profile["debug_assertions"],
                    f"Unoptimized measurement program {name}")
    return manifest_hash


def publish(flavor, archive):
    path = location(archive)
    suite = verify_suite(path.parent / "geist-suite", flavor)
    checksum = digest(path)
    path.with_name(path.name + ".sha256").write_text(f"{checksum}  {path.name}\n")
    output("archive", checksum)
    output("manifest", suite)
    summary(f"### {flavor.capitalize()} programs\n"
            f"Commit `{identity()['revision']}`, run `{identity()['run']}`\n\n"
            f"SHA-256 of `{path.name}` is `{checksum}`.\n\n"
            f"SHA-256 of the program manifest is `{suite}`.")


def extract(flavor, archive, expected, manifest):
    # The digest comes from the producing job, independently of the downloaded
    # archive. Never extract overlapping archives into one target directory.
    path = location(archive)
    require(digest(path) == expected, f"Archive digest mismatch for {flavor}")
    folder = path.parent / "geist-suite"
    require(not folder.exists(), "Use a fresh extraction")
    with tarfile.open(path) as tar:
        seen = set()
        for member in tar:
            name = Path(member.name)
            require(name.is_relative_to("geist-suite") and ".." not in name.parts
                    and name not in seen and (member.isfile() or member.isdir()),
                    f"Unexpected archive entry {member.name}")
            seen.add(name)
        tar.extractall(path.parent, filter="data")
    require(verify_suite(folder, flavor) == manifest, f"Manifest mismatch for {flavor}")


def seal(lane, directory, manifest, result, desktop="skipped"):
    # This also runs on a failing case, retaining partial logs and the original
    # matrix bytes. The index itself is outside the set of indexed files.
    require(lane in LANES, "Invalid report kind")
    folder = location(directory)
    folder.mkdir(exist_ok=True, parents=True)
    meta = dict(identity(), lane=lane, runner=result, software_desktop=desktop,
                sha256=files(folder))
    source = location(manifest)
    if source.exists():
        suite = load(source)
        meta.update(manifest_sha256=digest(source), programs=suite["programs"],
                    desktop_sha256=suite["sha256"].get("lince"))
    index = folder / "evidence.json"
    with index.open("x") as stream:
        json.dump(meta, stream, indent=2)
    output("index", digest(index))
    if "matrix.json" in meta["sha256"]:
        output("matrix", meta["sha256"]["matrix.json"])


def read_evidence(folder, lane):
    index = folder / "evidence.json"
    meta = load(index)
    require(meta["lane"] == lane and all(meta[k] == v for k, v in identity().items()),
            "Different run, revision or report kind")
    actual = files(folder)
    actual.pop("evidence.json")
    require(actual == meta["sha256"], "Evidence changed after capture")
    report = load(folder / "report.json")
    require(report["revision"] == meta["revision"] and report["suite_sha256"] == meta["manifest_sha256"],
            "Different revision or program manifest")
    for name, expected in report.get("artifacts", {}).items():
        require(actual.get(name) == expected, f"Wrong digest for {name}")
    for row in report["runs"]:
        if "log_sha256" in row:
            require(actual.get(row["case"] + ".log") == row["log_sha256"], "Changed harness log")
    return meta, report


def reference(directory, index_digest, matrix_digest, manifest):
    folder = location(directory)
    require(digest(folder / "evidence.json") == index_digest, "Different reference evidence")
    meta, report = read_evidence(folder, "regular")
    require(report["full"] and meta["manifest_sha256"] == manifest, "Wrong reference suite")
    require(meta["sha256"]["matrix.json"] == matrix_digest == report["measurements"]["sha256"],
            "Different reference matrix")
    require(load(folder / "matrix.json")["implementation_revision"] == meta["revision"],
            "Stale reference matrix")


def incomplete(required, runs):
    # Missing, repeated, filtered or failed programs cannot disappear from the
    # denominator. The product runner checks each Rust case inside a program.
    counts = Counter(r["case"] for r in runs)
    passed = {r["case"] for r in runs if r["outcome"] == "pass" and counts[r["case"]] == 1}
    return sorted((required | set(counts)) - passed)


def regular_cases(programs):
    required = {"protein", "particle", "upgrade", "provider", "worker", "scheduler", "headless",
                "geist", "interface", "study-restarts", "test-laboratory-geist_contracts", TRIAL}
    required.update(f"lingua-{op}-{name}" for op in ("check", "fmt")
                    for name in ("Design.lingua", "24-Verification.lingua"))
    required.update(k for k in programs if k.startswith("test-")
                    and k not in {"test-laboratory-" + t for t in METERS})
    return required


def trials(path):
    matrix = load(path)
    require(matrix["implementation_revision"] == identity()["revision"], "Stale matrix")
    require([c["stage"] for c in matrix["coverage"]] == list(range(1, 17)), "Missing stage")
    totals = Counter()
    misses = []
    for index, trial in enumerate(matrix["trials"]):
        for measurement in trial["measurements"]:
            verdict = measurement["verdict"]
            require(verdict in {"Pass", "Fail", "Unmeasured"}, "Unknown measurement verdict")
            totals[verdict] += 1
            if verdict != "Pass":
                misses.append(dict(measurement, trial=index, fixture=trial["fixture"],
                                   operation=trial["operation"], trace_digest=trial["trace_digest"]))
    require(matrix["trials"] and totals, "Empty worker matrix")
    return dict(sha256=digest(path), trials=len(matrix["trials"]), verdicts=dict(totals),
                missed_or_absent=misses, stages=matrix["coverage"])


def swing_scores(item, label, *, deployed):
    scores = item["scores"]
    require(len(scores) == item["trials"] == 48
            and item["successes"] == [sum(s["feasible"] for s in scores[i:i+16])
                                      for i in (0, 16, 32)]
            and item["passed"] == sum(item["successes"])
            and all(type(s["feasible"]) is bool and type(s["terminal_failure"]) is bool
                    and type(s["steps"]) is int and 0 < s["steps"] <= 20000
                    and type(s["decisions"]) is int and 0 <= s["decisions"] <= 1000
                    and (not s["feasible"] if s["terminal_failure"] else
                         (s["steps"] == 20000 and s["decisions"] == 1000)) for s in scores)
            and item["solver_steps"] == sum(s["steps"] for s in scores)
            and item["solver_steps"] <= item["step_limit"] == 960000,
            f"{label} swing totals disagree with per-start outcomes")
    if deployed:
        require(item["onnx_matches"] == sum(s["decisions"] for s in scores),
                f"Incomplete deployed replay for {label}")


def verify_stress(data, all_starts):
    starts = data["stress_starts"]
    combined = all_starts + starts
    require(len(starts) == 48 and all(s["split"] == "Stress" for s in starts)
            and len({s["seed"] for s in combined}) == len(combined)
            and len({(s["motion"]["angle"], s["motion"]["rate"])
                     for s in combined}) == len(combined)
            and all(s["target_degrees"] == (10, 20, 30)[i % 48 // 16]
                    for i, s in enumerate(combined)),
            "Expected distinct swing starts and the fixed three target groups")
    order = ["Delayed", "Heavy", "Gust", "Damped"]
    comparisons = data["stress_baselines"]
    require([s["condition"] for s in comparisons] == order, "Missing disturbance baseline")
    for pair in comparisons:
        for key in ("passive", "reference"):
            swing_scores(pair[key], f"{pair['condition']} {key}", deployed=False)
    for run in data["runs"]:
        require([name for name, _ in run["stress"]] == order
                and all(result["trials"] == 48 and 0 < result["steps"] <= 960000
                        and len(result["successes"]) == 3
                        and all(type(n) is int and 0 <= n <= 16 for n in result["successes"])
                        for _, result in run["stress"]), "Inconsistent stress comparison")
        fresh = run["fresh_regression"]
        swing_scores(fresh, "fresh", deployed=True)
        require(fresh["successes"] == run["learned"]["successes"]
                and fresh["solver_steps"] == run["learned"]["steps"]
                and fresh["passed"] == run["passed"],
                "Exported and trained results disagree on fresh starts")


def seeds(path):
    data = load(path)
    expected = {(name, seed) for name in ("PPO", "supervised") for seed in (7, 17, 27)}
    runs = data["runs"]
    require(data["profile"] == "release" and data["fixture"] == "swing"
            and data["seeds"] == [7, 17, 27] and len(data["final_starts"]) == 48
            and len(runs) == len(expected) and {(r["method"], r["seed"]) for r in runs} == expected,
            "Missing seed, method or held-out cohort")
    fixtures = Path("crates/laboratory/tests/fixtures/geist/v1")
    all_starts = list(data["final_starts"])
    for key, revision in (("historical", "a27d8c2b734bace655e32cf283b2f99cfcc90774"),
                          ("previous", "e3003a9d6b3a95fd2d2e70e073c0f307289156de"),
                          ("fourth", "d145adf886406d7ecb8560d5de538c4bcb223fcd")):
        original = load(fixtures / f"swing-{revision[:9]}.json")
        require(data[key + "_revision"] == revision and data[key + "_starts"] == original
                and len(original) == 48, f"Changed {key} swing cohort")
        all_starts.extend(original)
        for run in runs:
            old = run[key + "_regression"]
            swing_scores(old, key, deployed=True)
    require(len({s["seed"] for s in all_starts}) == len(all_starts)
            and len({(s["motion"]["angle"], s["motion"]["rate"]) for s in all_starts}) == len(all_starts)
            and all(s["split"] == "Final" for s in all_starts),
            "The four retained swing exams require independent held-out starts")
    verify_stress(data, all_starts)
    return [dict(method=r["method"], seed=r["seed"], passed=r["passed"], feasible=r["feasible"],
                 fresh_onnx_matches=r["fresh_regression"]["onnx_matches"],
                 historical_passed=r["historical_regression"]["passed"],
                 historical_steps=r["historical_regression"]["solver_steps"],
                 previous_passed=r["previous_regression"]["passed"],
                 previous_steps=r["previous_regression"]["solver_steps"],
                 fourth_passed=r["fourth_regression"]["passed"],
                 fourth_steps=r["fourth_regression"]["solver_steps"],
                 recommended=r["recommended"], reference=r["reference"]) for r in runs]


def validate_handoff(folder, report):
    # The two product processes submit separate logs. Re-read both pieces of
    # evidence in the aggregate job rather than trusting a producer's flag.
    root = Path(__file__).resolve().parents[2] / "crates/laboratory/tests"
    mounted = runpy.run_path(str(root / "geist_routes.py"))["mounted_handoff"]
    users = load(folder / "hillside-users.json")
    journey = load(folder / "occupied-journey.json")
    combined = report["combined"]
    require(mounted(users, journey) and combined["mounted_handoff"] is True
            and journey["revision"] == report["revision"]
            and journey["source_program"] == "test-laboratory-lince_laboratory"
            and journey["log_sha256"] == digest(folder / (journey["source_program"] + ".log")),
            "Mounted and occupied hillside publications disagree")
    return dict(continuation=journey["mounted"]["continuation"],
                operators=[user["route"] for user in users],
                workers=[s["workers"] for s in journey["schedules"]])


def verify_comparisons(folder, record):
    script = Path(__file__).resolve().parents[2] / "crates/laboratory/tests/geist_scores.py"
    scores = runpy.run_path(str(script))["assess"](load(folder / "matrix.json"))
    record["study_assessment"] = scores
    require(scores["complete"] and scores["comparisons"] == record["matrix"]["verdicts"],
            f"Unexplained worker observations: {scores['gaps']}")


def contract_review(report):
    """Reconcile named Rust verdicts against the regular suite's stage joins."""
    contracts = [r for r in report["runs"] if r["case"] == "test-laboratory-geist_contracts"]
    require(len(contracts) == 1 and contracts[0]["outcome"] == "pass", "Missing or repeated contracts")
    counts, cases = contracts[0]["tests"], contracts[0]["cases"]
    require(counts["passed"] == len(cases) >= 27 and set(cases.values()) == {"ok"}
            and all(counts[k] == 0 for k in ("failed", "ignored", "measured", "filtered")),
            "Incomplete or filtered contract suite")
    require(report["full"] and not report["unconfirmed_cases"]
            and set(report["stage_cases"]) == set(STAGES), "Missing or failed joins")
    runs = {r["case"]: r for r in report["runs"]}
    stages = {}
    for stage in STAGES:
        joined = report["stage_cases"][stage]
        require(joined and any(name.startswith("g" + stage + "::") for name in cases),
                f"Missing contracts or owner cases for group {stage}")
        for name, rows in joined.items():
            require(len(rows) == 1, f"Missing or repeated owner case {name}")
            row = rows[0]
            source = runs[row["program"]]
            require(row["case"].split("::")[-1] == name and row["suite"] == source["outcome"] == "pass"
                    and row["verdict"] == source["cases"][row["case"]] == "ok"
                    and row["log_sha256"] == source["log_sha256"], f"Unverified owner case {name}")
        stages[stage] = len(joined)
    return dict(tests=counts, stages=stages, log_sha256=contracts[0]["log_sha256"])


def aggregate(source, destination):
    source, destination = location(source), location(destination)
    destination.mkdir(parents=True, exist_ok=True)
    status = dict(identity(), hardware="unmeasured", reports={}, gaps=[], complete=False)
    outputs = status["reports"]
    for lane in LANES:
        record = outputs[lane] = {}
        folder = source / ("geist-evidence-" + ("" if lane == "regular" else lane + "-") + status["revision"])
        try:
            meta, report = read_evidence(folder, lane)
            record.update(index=digest(folder / "evidence.json"), result=meta["runner"],
                          manifest=meta["manifest_sha256"], attempt=meta["attempt"],
                          desktop_sha256=meta.get("desktop_sha256"))
            runs = report["runs"]
            if lane == "regular":
                # The worker comparison needs the authentic trial matrix even
                # if the independent inventory check rejects an owner case.
                # Preserve both results without granting software acceptance.
                record["matrix"] = trials(folder / "matrix.json")
                implementation = load(folder / "implementation.json")
                require(implementation.get("revision") == status["revision"]
                        and implementation.get("operations"), "Stale or missing source inventory")
                record["source_review"] = {
                    "declarations": implementation["operations"],
                    "direct_fixture": implementation.get("verified_fixture"),
                    "target_scene": implementation.get("verified_target_scene"),
                    "unexercised": len(implementation["unexercised"]),
                    "pending_classification": len(implementation["unreviewed_candidates"]),
                    "gaps": implementation["native_gaps"],
                    "verified": implementation["native_coverage_complete"],
                    "sha256": digest(folder / "implementation.json")
                }
                record["source_review"]["case_gaps"] = implementation["gaps"]
                require(not implementation["gaps"], "Incomplete source inventory or linked cases")
                record.update(desktop=meta["software_desktop"], unconfirmed=report["unconfirmed_cases"])
                required = regular_cases(meta["programs"])
                # Negative control: removing a required program must leave an explicit gap.
                filtered = [r for r in runs if r["case"] != TRIAL]
                require(TRIAL in incomplete(required, filtered), "A filtered sweep received completion credit")
                require(report["full"] and runs[0]["case"] == "protein", "Partial suite or wrong first case")
                require(meta["software_desktop"] == "success" and meta["sha256"].get("desktop.log"),
                        "Software desktop did not complete")
                record["contracts"] = contract_review(report)
                record["occupied"] = validate_handoff(folder, report)
                coverage = load(folder / "coverage.json")
                record["owners"] = coverage["by_owner"]
                require(coverage["declared"] > 0 and record["owners"] and load(folder / "native-routes.json"),
                        "Missing native inventory")
                with (folder / "native-operations.jsonl").open() as rows:
                    require(sum(1 for row in rows if row.strip()) == coverage["declared"],
                            "Native operation count changed")
            elif lane == "seeds":
                required = {SEED}
                record["swing"] = seeds(folder / (SEED + ".json"))
                require(runs[0]["measurement_sha256"] == meta["sha256"][SEED + ".json"],
                        "Seed measurements changed")
            else:
                required = {TRIAL}
                record.update(matrix=trials(folder / "matrix.json"), comparison=report["comparison"])
                comparison = record["comparison"]
                require("matrix" in outputs["regular"], "No validated regular matrix for comparison")
                require(report["full"] and comparison["reference_sha256"] == outputs["regular"]["matrix"]["sha256"]
                        and comparison["actual_sha256"] == record["matrix"]["sha256"]
                        and comparison["trials"] == record["matrix"]["trials"]
                        and not comparison["differences"], "Cross-profile mismatch")
                require((lane == "desktop") == ("worker_sha256" in report), "Wrong worker")
                if lane == "desktop":
                    require(report["worker_sha256"] == outputs["regular"]["desktop_sha256"],
                            "The desktop worker differs from the regular build")
                require(record["manifest"] == outputs["seeds"]["manifest"], "Different optimized bundle")
            if lane != "seeds":
                verify_comparisons(folder, record)
            record["missing_or_failed"] = incomplete(required, runs)
            require(not record["missing_or_failed"] and meta["runner"] == "success", "Incomplete program run")
        except (OSError, ValueError, KeyError, IndexError, TypeError) as exc:
            status["gaps"].append(dict(lane=lane, error=str(exc)))
    status["ci_complete"] = not status["gaps"]
    source_review = outputs["regular"].get("source_review", {})
    status["native_coverage_complete"] = bool(status["ci_complete"] and source_review
        and source_review["verified"] is True and not any(source_review["gaps"].values())
        and not source_review["unexercised"] and not source_review["pending_classification"])
    # Native receipt coverage and the actual occupied handoff must both join
    # before the software sweep can be credited. Physical samples are separate.
    status["software_complete"] = bool(status["native_coverage_complete"]
                                       and outputs["regular"].get("occupied"))
    # Correctness of the runner is independent from a model hitting every target.
    # The hardware pass can never be certified by these software-only jobs.
    (destination / "acceptance.json").write_text(json.dumps(status, indent=2, allow_nan=False) + "\n")
    measured = outputs["regular"].get("matrix", {}).get("verdicts", {})
    # Keep a compact, non-private receipt in the job log too. Expired ZIPs
    # still need a fresh run for an independent file-by-file audit.
    receipt = {key: status[key] for key in ("run", "attempt", "revision", "software_complete",
                                           "native_coverage_complete", "hardware")}
    receipt.update(contracts=outputs["regular"].get("contracts"), gaps=len(status["gaps"]),
                   indexes={k: v.get("index") for k, v in outputs.items()},
                   source={k: source_review.get(k) for k in ("declarations", "unexercised",
                                                            "pending_classification", "gaps")},
                   differences={k: len(v["comparison"]["differences"]) if "comparison" in v else None
                                for k, v in outputs.items() if k in ("optimized", "desktop")},
                   acceptance=digest(destination / "acceptance.json"))
    print("GEIST_SOFTWARE " + json.dumps(receipt, sort_keys=True))
    summary("### Geist software evidence\n"
            f"Run `{status['run']}`, attempt `{status['attempt']}`, revision `{status['revision']}`\n\n"
            f"Contract counts and joined cases per group are `{json.dumps(receipt['contracts'])}`. "
            f"Worker difference counts are `{json.dumps(receipt['differences'])}`. "
            f"The run has {len(status['gaps'])} failed or incomplete jobs. "
            f"Fixture verdict counts are `{json.dumps(measured, sort_keys=True)}`. "
            f"Native coverage gaps are `{json.dumps(source_review.get('gaps'), sort_keys=True)}`. "
            "Physical timing and allocation remain unmeasured.")
    require(status["ci_complete"], status["gaps"])


def require_native_coverage(acceptance):
    # Separate final gate. The archive and the earlier software verdict
    # survive an open native source, control site or receipt.
    status = load(location(acceptance) / "acceptance.json")
    require(all(status.get(k) == v for k,v in identity().items()), "Stale acceptance")
    require(status["ci_complete"] and status["native_coverage_complete"] and status["software_complete"],
            "Incomplete native coverage. Inspect implementation.json and operation-evidence.jsonl.")


if __name__ == "__main__":
    require(os.environ.get("GITHUB_ACTIONS") == "true", "Only run in an Actions checkout")
    action, *args = sys.argv[1:]
    commands = {"publish": publish, "extract": extract, "seal": seal,
                "reference": reference, "aggregate": aggregate, "native": require_native_coverage}
    if action == "targets":
        cargo_arguments(args)
    else:
        commands[action](*args)
