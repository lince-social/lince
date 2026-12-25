import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time


def seconds(command, **options):
    started = time.monotonic()
    subprocess.run(command, check=True, **options)
    return time.monotonic() - started


def measure(variant):
    triple = os.environ["BUILD_TARGET"]
    result = Path("target/measurements")
    result.mkdir(parents=True, exist_ok=True)
    build = ["cargo", "build", "--locked", "-p", "lince", "--bin", "lince",
             "--features", "instinct,park,facade", "--timings"]
    cache = Path("target/thinlto").resolve()
    if variant in ("dev-0", "dev-1"):
        mode = "debug"
        os.environ["CARGO_PROFILE_DEV_OPT_LEVEL"] = variant[-1]
        binary = Path("target/debug/lince")
    elif variant in ("release", "cached-lto", "release-cgu1"):
        mode = "release"
        build.extend(["--release", "--target", triple])
        os.environ["CARGO_PROFILE_RELEASE_LTO"] = "thin"
        binary = Path("target") / triple / "release/lince"
        if variant == "release-cgu1":
            os.environ["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"] = "1"
        if variant == "cached-lto":
            sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
            linker = Path("target/ld.lld").resolve()
            linker.symlink_to(Path(sysroot) / "lib/rustlib" / triple / "bin/rust-lld")
            subprocess.run([linker, "--version"], check=True)
            cache.mkdir(exist_ok=True)
            os.environ["RUSTFLAGS"] = (
                f"-D warnings -C linker-plugin-lto -C linker=clang -C link-arg=--ld-path={linker} "
                f"-C link-arg=-Wl,--thinlto-cache-dir={cache} -C link-arg=-Wl,--lto-O3 "
                f"-C link-arg=-Wl,--thinlto-jobs={len(os.sched_getaffinity(0))}"
            )
    else:
        raise ValueError(variant)
    if binary.exists():
        raise SystemExit("Expected an empty build directory")
    cold = seconds(build)
    first = binary.stat().st_mtime_ns
    cached = {p.name: p.stat().st_mtime_ns for p in cache.glob("llvmcache-*")}
    noop = seconds(build)
    if binary.stat().st_mtime_ns != first:
        raise SystemExit("The unchanged build relinked the application")
    os.utime("crates/driver-case/src/lib.rs")
    edited = seconds(build)
    if binary.stat().st_mtime_ns == first:
        raise SystemExit("The simulated edit did not rebuild the application")
    reused = sum(cached.get(p.name) == p.stat().st_mtime_ns for p in cache.glob("llvmcache-*"))
    if variant == "cached-lto" and not reused:
        raise SystemExit("No cached ThinLTO objects survived the warm link")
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
    data = dict(variant=variant, revision=os.environ["GITHUB_SHA"], cases=cases, counts=counts,
                suite_ms={name: statistics.median(times) for name, times in durations.items()},
                cold=cold, unchanged=noop, edited=edited, bytes=binary.stat().st_size,
                tests=statistics.median(samples), trials=samples, retained_objects=reused,
                initial_objects=len(cached), cpus=len(os.sched_getaffinity(0)))
    (result / "sample.json").write_text(json.dumps(data, indent=2))
    print(json.dumps(data, indent=2))


def compare(rows, output):
    print("Times in seconds. Tests use the median of three runs of Protein, Edit and Input.", file=output)
    print("\n|Build|Cold|No change|After edit|Tests|Cold + tests|Edit + tests|MiB|", file=output)
    print("|---|---:|---:|---:|---:|---:|---:|---:|", file=output)
    for name, row in sorted(rows.items()):
        test = row["tests"]
        print(f'|{name}|{row["cold"]:.1f}|{row["unchanged"]:.1f}|{row["edited"]:.1f}|{test:.1f}|'
              f'{row["cold"] + test:.1f}|{row["edited"] + test:.1f}|{row["bytes"] / 2**20:.1f}|', file=output)
    suites = sorted({suite for row in rows.values() for suite in row.get("suite_ms", {})})
    if suites:
        print("\nMedian suite time in milliseconds on the null host.\n", file=output)
        print("|Build|" + "|".join(suites) + "|", file=output)
        print("|---|" + "---:|" * len(suites), file=output)
        for name, row in sorted(rows.items()):
            times = row.get("suite_ms", {})
            print(f"|{name}|" + "|".join(f"{times[s]:.1f}" if s in times else "—" for s in suites) + "|", file=output)
    for pair in [("dev-0", "dev-1"), ("release", "cached-lto"), ("release", "release-cgu1")]:
        if not all(name in rows for name in pair):
            continue
        left, right = (rows[name] for name in pair)
        if any(left[key] != right[key] for key in ("revision", "cases", "cpus")):
            print(f"\nIncomparable inputs for {' and '.join(pair)}.", file=output)
            continue
        if pair[0] == "release":
            ratio = right["tests"] / left["tests"]
            print(f"\n{pair[1]} took {ratio:.3f}× the release test time on the null host.", file=output)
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
            compare({sample["variant"]: sample for sample in samples}, output)
    else:
        measure(sys.argv[1])
