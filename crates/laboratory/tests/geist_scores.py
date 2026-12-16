"""Separate unsuccessful candidates from missing or contradictory trial evidence."""
from collections import Counter
from hashlib import sha256
import json
import math
import operator
import re


# The ordered sweep in geist.rs publishes each exported policy immediately
# before its replay. Pin the names, units and directions of its 612 checks
# from 609576173, not their outcomes, run-dependent baselines or trace hashes.
LAYOUT = "2b0a95acf70cd87047f53b32ea7e95d58a13d69c2d3da17920c663c23b612a09"
COMPARE = dict(Equal=operator.eq, AtMost=operator.le, AtLeast=operator.ge,
               Below=operator.lt, Above=operator.gt)
TRAINED = ("Swing supervised", "Swing reinforcement (PPO)")
OPTIONAL = ("Hand demonstration", "Policy import")
REVERSALS = "late swing reversals"
ERROR = "maximum late peak error"
FEASIBLE = "deployed score feasible"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(value):
    return (isinstance(value, list) and len(value) == 32 and any(value)
            and all(type(n) is int and 0 <= n < 256 for n in value))


def number(value):
    return type(value) in (int, float) and math.isfinite(value)


def check_trace(trial):
    require(trial["operation"] == "laboratory.geist/1" and trial["ticket"]["trial"] == 1
            and trial["ticket"]["epoch"] == 0 and trial["enforcement"].strip()
            and trial["mode"] == "worker simulation, interaction path unobserved"
            and type(trial["reported_feasible"]) is bool,
            "missing worker identity, ticket or verdict")
    require(all(type(trial[k]) is int and trial[k] >= 0 for k in ("trace_bytes", "elapsed_ms", "steps"))
            and 0 < trial["trace_bytes"] <= 32 << 20
            and (trial["steps"] or trial["fixture"] == "Policy import"), "invalid trace costs")
    roles, grants = trial["roles"], trial["authority"]
    require(isinstance(roles, dict) and roles and all(k and digest(v) for k, v in roles.items()),
            "missing bound roles")
    require(isinstance(grants, list) and all(
        g["version"] == 1 and g["role"] in roles and g["action"].strip() and g["resource"].strip()
        for g in grants), "unbound capability")
    if trial["fixture"] in TRAINED + OPTIONAL + ("Demonstration", "Policy replay"):
        require(grants == [dict(role="hinge", action="torque", version=1, resource="simulation")],
                "wrong swing authority")
    else:
        require(bool(grants) == (trial["fixture"] not in ("Room Ordinary", "Forecast")),
                "missing or unexpected action authority")


def check_row(row):
    observed, expected = row["observed"], row["expected"]
    require(number(expected) and row["absolute_tolerance"] == 0,
            "invalid threshold or unsupported tolerance")
    actual = "Unmeasured"
    if observed is not None:
        require(number(observed), "non-finite observation")
        require(row["unit"] != "boolean" or observed in (0, 1), "non-boolean observation")
        actual = "Pass" if COMPARE[row["relation"]](observed, expected) else "Fail"
    require(row["verdict"] == actual, f"incorrect verdict for {row['reference']}")


def candidate(trial, rows, previous, details):
    """Only these named observations may lose against the positive controls."""
    name = trial["fixture"]
    feasible = trial["reported_feasible"]
    allowed = set()

    def score(key, threshold):
        row = rows[key]
        require(row["expected"] == threshold, f"changed criterion for {key}")
        return row["observed"]

    if name == "Hand demonstration":
        require(score("recorded hand demonstration", 1) == score("independent deployment artifact", 1) == 1,
                "missing recorded lesson or deployment")
        require(score("unassisted control", 1) == feasible, "unverified hand lesson")
        allowed.add("unassisted control")
        details.append(dict(fixture=name, feasible=feasible))
    elif name == "Policy replay":
        origin, prior = previous
        require(origin in TRAINED + OPTIONAL, "missing producer of replayed policy")
        for key, expected in (("deployed period", 20_000_000), ("deployed hold", 20),
                              ("deployed decisions", 1000), ("recorded requests", 1000),
                              ("deployed integration", 20_000), ("sampled decisions", 100),
                              ("time-aligned actions", 1), ("replay retains input artifact", 1),
                              ("native package and golden vectors valid", 1),
                              ("refused actions", 0), ("terminal failure", 0)):
            require(score(key, expected) == expected, f"incomplete replay at {key}")
        count, error, peak = score(REVERSALS, 4), score(ERROR, 2), score("maximum swing", 45)
        require(score(FEASIBLE, 1) == feasible, "wrong replay feasibility")
        if feasible:
            require(count >= 4 and count == int(count) and 0 <= error <= 2 and 20 - error <= peak <= 45,
                    "missing physical evidence for a successful swing")
        else:
            require(origin in OPTIONAL and count == peak == 0 and error is None,
                    "only a stationary lesson or observation-only import can lack a peak")
            allowed.update((REVERSALS, ERROR, FEASIBLE))
        if origin in TRAINED:
            require(all(prior[k]["observed"] == rows[k]["observed"]
                        for k in (REVERSALS, ERROR, "maximum swing")), "trained and replayed motion differ")
        if origin == "Hand demonstration":
            require(not prior["unassisted control"]["observed"] or feasible,
                    "successful lesson failed its deployment")
        details.append(dict(fixture=name, trained_by=origin, feasible=feasible,
                            reversals=count, peak_error_deg=error, maximum_deg=peak))
    else:
        require(feasible, "required control was infeasible")
        if name in TRAINED:
            require(score("passive final baseline", 0) == 0
                    and score("matched energy reference", 48) == score("three targets held out", 48) == 48
                    and all(score(f"held starts at {d} degrees", 16) == 16 for d in (10, 20, 30)),
                    "missing successful training or independent control")
        if name == "Policy import":
            require(score("observation only import", 1) == score("artifact retained", 1) == 1,
                    "incomplete observation-only import")
        if name == "Forecast":
            errors = []
            for horizon in range(1, 9):
                key = f"decoded vs linear at horizon {horizon}"
                value = score(key, 0)
                require(number(value) and score(f"owner recurrence at horizon {horizon}", 0) == 0
                        and score(f"validation choice vs stronger baseline at horizon {horizon}", 0) <= 0,
                        f"missing owner or baseline comparison at horizon {horizon}")
                allowed.add(key)
                errors.append(value)
            details.append(dict(fixture=name, decoded_minus_linear=errors,
                                worse_horizons=sum(x > 0 for x in errors)))
    misses = [k for k, row in rows.items() if row["verdict"] != "Pass" and k not in allowed]
    require(not misses, "unaccounted observation " + ", ".join(misses))


def assess(matrix: dict) -> dict:
    gaps, details, counts = [], [], Counter()
    label = "matrix"
    try:
        trials = matrix["trials"]
        counts.update(m["verdict"] for t in trials for m in t["measurements"])
        require(matrix["schema"] == 2 and re.fullmatch("[a-f0-9]{40}", matrix["implementation_revision"]),
                "missing version or revision")
        fields = ("stage", "reference", "unit", "relation")
        layout = [[t["fixture"], t["seed"], [[m[k] for k in fields] for m in t["measurements"]]]
                  for t in trials[::2]]
        require(len(trials) == 64 and sha256(json.dumps(layout, separators=(",", ":")).encode()).hexdigest()
                == LAYOUT, "missing, reordered or changed fixture or measurement")
        previous = None
        totals = Counter()
        seen = set()
        for i in range(0, len(trials), 2):
            t, repeat = trials[i:i+2]
            label = f"trial {i} {t['fixture']}"
            require(t["repeated_trace"] is None and repeat["repeated_trace"] is True
                    and {**t, "elapsed_ms":0, "repeated_trace":True} == {**repeat, "elapsed_ms":0},
                    "original and repeated evidence differ")
            check_trace(t)
            check_trace(repeat)
            for field in ("source", "observations", "suite", "evaluator", "trace_digest", "input_digest", "task"):
                value = t["ticket"][field] if field == "task" else t[field]
                require(digest(value), f"missing {field} identity")
                if field in ("task", "trace_digest", "input_digest"):
                    identity = field, bytes(value)
                    require(identity not in seen, f"reused {field}")
                    seen.add(identity)
            rows = {}
            for row in t["measurements"]:
                check_row(row)
                rows[row["reference"]] = row
                totals[row["stage"], row["verdict"]] += 2
            candidate(t, rows, previous, details)
            previous = t["fixture"], rows
        label = "coverage"
        require([c["stage"] for c in matrix["coverage"]] == list(range(1, 17)), "missing stages")
        for c in matrix["coverage"]:
            stage = c["stage"]
            # Matrix::new also reserves one explicit unresolved scene row per stage.
            require((c["passing_measurements"], c["failing_measurements"], c["unmeasured"]) ==
                    (totals[stage, "Pass"], totals[stage, "Fail"], 1 + totals[stage, "Unmeasured"]),
                    f"incorrect stage {stage} totals")
    except (KeyError, ValueError, TypeError, AttributeError, OverflowError) as exc:
        gaps.append(f"{label} {exc}")
    return dict(complete=not gaps, gaps=gaps, comparisons=dict(counts), candidates=details)
