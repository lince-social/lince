import json
import math
import mmap
import os
from pathlib import Path
import resource
import statistics
import subprocess
import sys
import time


def seconds(command, **options):
    started = time.monotonic()
    subprocess.run(command, check=True, **options)
    return time.monotonic() - started


def timing_units(report):
    try:
        data = report.read_text().partition("const UNIT_DATA = ")[2]
        units, _ = json.JSONDecoder().raw_decode(data.lstrip())
        return units
    except (OSError, ValueError):
        print("::warning::Could not read Cargo timings")
        return []


def frontend_times(report):
    names = {"engine", "lince-cell-services", "lince-cell", "lince-interface"}
    return {
        unit["name"]: times["end"] - times["start"]
        for unit in timing_units(report) if unit["name"] in names and not unit["target"]
        for stage, times in unit["sections"] or [] if stage == "frontend"
    }


def binary_seconds(report):
    return next((unit["duration"] for unit in timing_units(report)
                 if unit["name"] == "lince" and unit["target"].strip() == 'lince "bin"'), None)


def contains(binary, text):
    with binary.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as image:
        return image.find(text) >= 0


def edited_build(command, binary, source):
    before = b"repeat needs 1 to 100 iterations and cannot nest"
    after = before + b" (build timing)"
    original = source.read_bytes()
    if original.count(before) != 1 or after in original:
        raise ValueError("Expected one unmodified driver error message")
    if not contains(binary, before) or contains(binary, after):
        raise ValueError("Missing original driver error message in the binary")
    try:
        source.write_bytes(original.replace(before, after))
        elapsed = seconds(command)
        if not contains(binary, after):
            raise ValueError("The rebuilt binary did not include the edit")
        return elapsed
    finally:
        source.write_bytes(original)


def code_copies(binary):
    names = {
        b"protein::transfers::occurrences::project::{closure#0}": "Occurrences",
        b"<protein::transfers::rows::RowQuery>::project::{closure#0}": "Rows",
        b"<engine::Engine>::import_ops_inner::{closure#0}": "Import",
        b"<engine::Engine>::apply_imported_ops::{closure#0}": "Import",
        b"<engine::Engine>::materialise::{closure#0}": "Materialise",
    }
    addresses = {name: set() for name in names.values()}
    command = ["nm", "-S", "--no-sort", "--defined-only", "--demangle=rust", binary]
    with subprocess.Popen(command, stdout=subprocess.PIPE) as symbols:
        for line in symbols.stdout:
            fields = line.split(None, 3)
            if len(fields) == 4 and fields[2] in (b"t", b"T"):
                name = names.get(fields[3].rstrip().partition(b".llvm.")[0])
                if name:
                    addresses[name].add(fields[0])
        if symbols.wait():
            raise RuntimeError("Could not read the application symbols")
    return {name: len(values) for name, values in addresses.items()}


def measure(variant):
    if os.environ.get("GITHUB_ACTIONS") != "true":
        raise SystemExit("Use an isolated GitHub Actions checkout for the edit benchmark")
    triple = os.environ["BUILD_TARGET"]
    result = Path("target/measurements")
    result.mkdir(parents=True, exist_ok=True)
    build = ["cargo", "build", "--locked", "-p", "lince", "--bin", "lince",
             "--features", "instinct,park,facade", "--timings"]
    cache = Path("target") / triple / "release/thinlto"
    if variant in ("dev-serial", "release-serial"):
        os.environ["LINCE_RUSTC_FRONTEND_JOBS"] = "1"
    if variant in ("dev-0", "dev-1", "dev-serial"):
        mode = "debug"
        os.environ["CARGO_PROFILE_DEV_OPT_LEVEL"] = "1" if variant == "dev-1" else "0"
        binary = Path("target/debug/lince")
    elif variant in ("release", "cached-lto", "release-cgu1", "release-serial"):
        mode = "release"
        subprocess.run(["cargo", "build", "--locked", "-p", "xtask"], check=True)
        build = ["target/debug/xtask", "release", "--desktop-only", "--target", triple]
        os.environ["CARGO_PROFILE_RELEASE_LTO"] = "thin"
        binary = Path("target") / triple / "release/lince"
        if variant == "release-cgu1":
            os.environ["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"] = "1"
        if variant == "cached-lto":
            build.append("--cached")
    else:
        raise ValueError(variant)
    if binary.exists():
        raise SystemExit("Expected an empty build directory")
    cold = seconds(build)
    peak_kib = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    timing = Path("target/cargo-timings/cargo-timing.html")
    frontend = frontend_times(timing)
    cold_bin = binary_seconds(timing)
    first = binary.stat().st_mtime_ns
    size = binary.stat().st_size
    cached = {p.name: p.stat().st_mtime_ns for p in cache.glob("llvmcache-*")}
    noop = seconds(build)
    if binary.stat().st_mtime_ns != first:
        raise SystemExit("The unchanged build relinked the application")
    info = result / "build-info.json"
    info.write_bytes(subprocess.check_output([binary, "--build-info"]))
    subprocess.run(["bash", ".github/scripts/build-identity.sh", mode, info], check=True)
    samples = []
    counts = {}
    cases = {}
    durations = {}
    suites = ["protein", "edit", "input"]
    for attempt in range(3):
        with (result / f"trial-{attempt}.log").open("w") as log:
            samples.append(seconds(["bash", ".github/scripts/desktop-smoke.sh", binary, *suites], stdout=log))
        for suite in suites:
            report = json.loads(Path(f"target/desktop-smoke/{suite}.json").read_text())
            if report["failed"] or not report["total"] or report["passed"] != report["total"]:
                raise SystemExit(f"Incomplete suite {suite}")
            if report["host"] != "null" or report["stopped"] or report["total"] != len(report["cases"]):
                raise SystemExit(f"Invalid test report for {suite}")
            counts[suite] = report["total"]
            names = sorted((case["case"], case["steps_run"]) for case in report["cases"])
            if cases.setdefault(suite, names) != names:
                raise SystemExit(f"Cases or step counts changed for {suite}")
            durations.setdefault(suite, []).append(report["ms"])
    copies = code_copies(binary)
    edited = edited_build(build, binary, Path("crates/driver-case/src/lib.rs"))
    edited_bin = binary_seconds(timing)
    reused = sum(cached.get(p.name) == p.stat().st_mtime_ns for p in cache.glob("llvmcache-*"))
    if variant == "cached-lto" and not reused:
        raise SystemExit("No cached ThinLTO objects survived the warm link")
    data = dict(variant=variant, revision=os.environ["GITHUB_SHA"], cases=cases, counts=counts,
                suite_ms={name: statistics.median(times) for name, times in durations.items()},
                cold=cold, unchanged=noop, edited=edited, bytes=size, copies=copies, peak_kib=peak_kib,
                frontend=frontend, cold_bin=cold_bin, edited_bin=edited_bin,
                tests=statistics.median(samples), trials=samples, retained_objects=reused,
                initial_objects=len(cached), cpus=len(os.sched_getaffinity(0)))
    (result / "sample.json").write_text(json.dumps(data, indent=2))
    print(json.dumps(data, indent=2))


def aggregate(samples, expected, output):
    rows = {}
    print("Compile times in seconds. Each row averages independent runners. Ranges show the fastest and slowest runs.", file=output)
    print("\n|Build|Completed|Cold range|After edit range|Cold binary step|Edited binary step|", file=output)
    print("|---|---:|---:|---:|---:|---:|", file=output)
    for name in sorted({s["variant"] for s in samples}):
        group = [s for s in samples if s["variant"] == name]
        row = dict(group[0])
        if any(s[k] != row[k] for s in group for k in ("revision", "cases", "cpus")):
            raise ValueError(f"Incomparable samples for {name}")
        for key in ("cold", "unchanged", "edited", "bytes"):
            row[key] = statistics.mean(s[key] for s in group)
        row["tests"] = statistics.median(t for s in group for t in s["trials"])
        row["peak_kib"] = max(s["peak_kib"] for s in group)
        for key in ("initial_objects", "retained_objects"):
            row[key] = sum(s[key] for s in group)
        for key in ("frontend", "suite_ms"):
            row[key] = {k: statistics.mean(s[key][k] for s in group)
                        for k in row[key] if all(k in s[key] for s in group)}
        rows[name] = row
        ranges = []
        for key in ("cold", "edited"):
            values = [s[key] for s in group]
            ranges.append(f"{min(values):.1f}–{max(values):.1f}")
        for key in ("cold_bin", "edited_bin"):
            values = [s[key] for s in group if s.get(key) is not None]
            ranges.append(f"{statistics.mean(values):.1f}" if len(values) == len(group) else "—")
        print(f"|{name}|{len(group)}/{expected}|" + "|".join(ranges) + "|", file=output)
    return rows


def compare(rows, output):
    print("\nTimes in seconds. Tests use the median of all Protein, Edit and Input trials.", file=output)
    print("\n|Build|Cold|No change|After edit|Tests|Cold + tests|Edit + tests|MiB|", file=output)
    print("|---|---:|---:|---:|---:|---:|---:|---:|", file=output)
    for name, row in sorted(rows.items()):
        test = row["tests"]
        print(f'|{name}|{row["cold"]:.1f}|{row["unchanged"]:.1f}|{row["edited"]:.1f}|{test:.1f}|'
              f'{row["cold"] + test:.1f}|{row["edited"] + test:.1f}|{row["bytes"] / 2**20:.1f}|', file=output)
    for key, title in [("frontend", "Cold build frontend time in seconds per crate."),
                       ("suite_ms", "Mean of per-run suite medians in milliseconds on the null host.")]:
        columns = sorted({column for row in rows.values() for column in row.get(key, {})})
        if not columns:
            continue
        print(f"\n{title}\n", file=output)
        print("|Build|" + "|".join(columns) + "|", file=output)
        print("|---|" + "---:|" * len(columns), file=output)
        for name, row in sorted(rows.items()):
            times = row.get(key, {})
            print(f"|{name}|" + "|".join(f"{times[s]:.1f}" if s in times else "—" for s in columns) + "|", file=output)
    for name, row in sorted(rows.items()):
        if row.get("initial_objects"):
            print(f'\n{name} retained {row["retained_objects"]} of {row["initial_objects"]} ThinLTO objects after the edit.', file=output)
        if row.get("peak_kib"):
            print(f'\n{name} peak memory for the largest cold build process was {row["peak_kib"] / 1024:.0f} MiB.', file=output)
        if row.get("copies"):
            counts = ", ".join(f"{key} {value}" for key, value in row["copies"].items())
            print(f"\n{name} distinct code addresses for selected async functions — {counts}.", file=output)
    pairs = [("dev-0", "release"), ("dev-0", "dev-1"), ("release", "cached-lto"), ("release", "release-cgu1"),
             ("dev-0", "dev-serial"), ("release", "release-serial")]
    for pair in pairs:
        if not all(name in rows for name in pair):
            continue
        left, right = (rows[name] for name in pair)
        if any(left[key] != right[key] for key in ("revision", "cases", "cpus")):
            print(f"\nIncomparable inputs for {' and '.join(pair)}.", file=output)
            continue
        if pair[0] == "release":
            ratio = right["tests"] / left["tests"]
            print(f"\n{pair[1]} took {ratio:.3f}× the release test time on the null host.", file=output)
        if pair[1].endswith("-serial"):
            cold = (left["cold"] / right["cold"] - 1) * 100
            edit = (left["edited"] / right["edited"] - 1) * 100
            print(f"\n{pair[0]} compile time compared with {pair[1]} was {cold:+.1f}% cold and {edit:+.1f}% after the edit.", file=output)
        for job in ("cold", "edited"):
            totals = {name: rows[name][job] + rows[name]["tests"] for name in pair}
            best = min(totals, key=totals.get)
            gap = abs(totals[pair[0]] - totals[pair[1]])
            if gap >= 0.1:
                print(f"\n{best} finished the {job} build and one test pass {gap:.1f} s sooner.", file=output)
            faster, slower = sorted(pair, key=lambda name: rows[name][job])
            extra = rows[slower][job] - rows[faster][job]
            saved = rows[faster]["tests"] - rows[slower]["tests"]
            if extra > 0 and saved > 0:
                print(f'\n{slower} recovers the extra {job} build time after {math.ceil(extra / saved)} test passes.', file=output)


if __name__ == "__main__":
    if sys.argv[1] == "report":
        samples = [json.loads(p.read_text()) for p in Path("target/results").rglob("sample.json")]
        if not samples:
            raise SystemExit("No successful measurements")
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as output:
            rows = aggregate(samples, int(os.environ.get("EXPECTED_TRIALS", "1")), output)
            compare(rows, output)
    else:
        measure(sys.argv[1])
