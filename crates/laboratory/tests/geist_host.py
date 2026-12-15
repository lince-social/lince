"""Validate the raw samples emitted by the prebuilt, optimized host cases."""
import json
from pathlib import Path


CASES = (
    "geist::adoption::tests::measure_durable_publication",
    "geist::site::tests::measure_context_cold_warm_and_one_visible_delta",
    "geist::runtime::idle::measure_greeting_idle_and_release",
)


def percentiles(values):
    samples = sorted(values)
    if len(samples) != 100 or any(type(n) is not int or n < 0 for n in samples):
        raise ValueError("Expected 100 monotonic measurements per scale")
    return dict(p50=samples[49], p95=samples[94], p99=samples[98], maximum=samples[99])


def collect(log, destination, *, reference):
    rows = [json.loads(line.removeprefix("GEIST_HOST "))
            for line in Path(log).read_text(errors="replace").splitlines()
            if line.startswith("GEIST_HOST ")]
    expected = {("adoption", n) for n in [1, 10, 100]}
    expected |= {("context", n) for n in [10_000, 100_000, 1_000_000]}
    expected |= {("headless kernel and local policy", n) for n in [1, 10, 100, 1000]}
    failures = []
    seen = set()
    report = dict(reference=reference, rows=rows, failures=failures)
    try:
        for row in rows:
            scope = row["scope"]
            size = row.get("pages", row.get("placements", row.get("roles")))
            key = (scope, size)
            if key in seen or key not in expected:
                raise ValueError(f"Duplicate or unknown measurement {key}")
            seen.add(key)
            if scope == "adoption":
                samples = row["samples"]
                phases = ("open_ns", "prepare_ns", "durable_ns", "publish_ns", "ack_ns",
                          "total_ns", "reopen_ns", "retry_ns")
                stats = row["percentiles"] = {name: percentiles(r[name] for r in samples)
                                               for name in phases}
                if (row["validations"] != 101 or row["recovered_receipts"] != 101
                        or row["duplicate_retries"] != 101 or row["conflicts"]
                        or row["bytes"] != size * 4096 or row["writer"] != "exclusive"
                        or any(r["total_ns"] != r["open_ns"] + r["prepare_ns"] + r["ack_ns"]
                               or r["ack_ns"] < r["durable_ns"] + r["publish_ns"]
                               for r in [row["cold"], *samples])):
                    failures.append(f"Inconsistent adoption or recovery {size}")
                if reference:
                    if stats["ack_ns"]["p95"] > 5_000_000:
                        failures.append(f"Acknowledgement p95 exceeded 5 ms at {size} pages")
                    if max(stats["durable_ns"]["maximum"], row["cold"]["durable_ns"]) > 50_000_000:
                        failures.append(f"Durability exceeded 50 ms at {size} pages")
            elif scope == "context":
                summary = percentiles(row["samples_ns"])
                if (row["hits"] != 100 or row["first_bytes"] > 32_768
                        or row["first_bytes"] != row["first_tokens"]
                        or row["first_tokens"] + row["reply_tokens"] > row["token_limit"]
                        or row["delta_tokens"] + row["reply_tokens"] > row["token_limit"]
                        or row["delta_bytes"] >= row["first_bytes"] or row["cells"] > 256
                        or row["candidates"] > 4096 or summary["p95"] != row["warm_p95_ns"]):
                    failures.append(f"Unbounded or inconsistent region page at {size}")
                if reference and summary["p95"] > 50_000_000:
                    failures.append(f"Warm first page p95 exceeded 50 ms at {size}")
            else:
                if (row["idle_evaluations"] or row["kernel_wakes_while_idle"]
                        or row["evaluations_after_trigger"] != size or row["remaining_active"]
                        or row["next_due"] is not None or row["admission_limit"] != 1000
                        or row["idle_simulated_ns"] != 60_000_000_000 - 1):
                    failures.append(f"Inconsistent sleeping or release at {size}")
                if reference and size == 1000 and (
                        not row["wall_minute"] or row["idle_wall_ns"] < 60_000_000_000):
                    failures.append("Missing idle minute")
        if seen != expected:
            failures.append(f"Missing host cases {sorted(expected - seen)}")
    except Exception as exc:
        failures.append(str(exc))
        raise
    finally:
        Path(destination).write_text(json.dumps(report, indent=2))
    return failures
