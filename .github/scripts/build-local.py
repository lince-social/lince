import json
import os
from pathlib import Path
import runpy
import shutil
import statistics
import subprocess
import tempfile


bench = runpy.run_path(str(Path(__file__).with_name("build-bench.py")))
edits = {
    "cli": ("crates/lince/src/main.rs", b"Print build revision, target and capabilities as JSON"),
    "driver": ("crates/driver-case/src/lib.rs", b"repeat needs 1 to 100 iterations and cannot nest"),
    "engine": ("crates/engine/src/lib.rs", b"Could not expire sync history"),
}


def trials(command, binary, build, repetitions):
    originals = {Path(path): Path(path).read_bytes() for path, _ in edits.values()}
    for path, text in edits.values():
        if originals[Path(path)].count(text) != 1 or not bench["contains"](binary, text):
            raise ValueError(f"Missing or ambiguous benchmark input in {path}")
    try:
        for trial in range(1, repetitions + 1):
            modified = binary.stat().st_mtime_ns
            row = build(command, "unchanged", trial)
            if binary.stat().st_mtime_ns != modified:
                raise ValueError("The unchanged build relinked the application")
            yield row
            for name, (path, text) in edits.items():
                marker = text + f" (timing {trial})".encode()
                source = Path(path)
                source.write_bytes(originals[source].replace(text, marker))
                row = build(command, name, trial)
                if not bench["contains"](binary, marker):
                    raise ValueError(f"The executable is missing edit {name} {trial}")
                yield row
    finally:
        for source, original in originals.items():
            source.write_bytes(original)


def summary(rows):
    groups = {}
    for row in rows:
        group = groups.setdefault(row["profile"], {}).setdefault(row["change"], [])
        group.append(row)
    result = {}
    for profile, changes in groups.items():
        result[profile] = {}
        for change, values in changes.items():
            elapsed = [row["seconds"] for row in values]
            final = [row["binary_seconds"] for row in values if row["binary_seconds"] is not None]
            result[profile][change] = dict(samples=len(values), mean=statistics.mean(elapsed),
                                           minimum=min(elapsed), maximum=max(elapsed),
                                           binary_mean=statistics.mean(final) if final else None)
    return result


def measure(output, revision, repetitions=3):
    result = output / "measurements"
    result.mkdir(exist_ok=True)
    print(f"Writing rebuild timings to {result}", flush=True)
    triple = subprocess.check_output(["rustc", "--print", "host-tuple"], text=True).strip()
    os.environ.update(LINCE_REVISION=revision, RUST_MIN_STACK="33554432", RUSTC_WRAPPER="",
                      GITHUB_SHA=revision, BUILD_TARGET=triple)
    for name in ("CARGO_INCREMENTAL", "CARGO_PROFILE_DEV_OPT_LEVEL", "CARGO_PROFILE_RELEASE_LTO"):
        os.environ.pop(name, None)
    rows = []
    failures = {}

    def record(row=None):
        if row is not None:
            rows.append(row)
            print(json.dumps(row), flush=True)
        report = dict(revision=revision, target=triple, seconds=summary(rows), trials=rows, failures=failures)
        (result / "summary.tmp").write_text(json.dumps(report, indent=2))
        (result / "summary.tmp").replace(result / "summary.json")

    for profile in ("dev", "cached-lto", "release"):
        target = output if profile == "dev" else output / profile
        os.environ["CARGO_TARGET_DIR"] = str(target)
        timing = target / "cargo-timings/cargo-timing.html"

        def build(command, change, trial):
            prefix = result / f"{profile}-{change}-{trial}"
            with prefix.with_suffix(".log").open("w") as log:
                elapsed = bench["seconds"](command, stdout=log, stderr=subprocess.STDOUT)
            if timing.exists():
                shutil.copyfile(timing, prefix.with_suffix(".html"))
            final = bench["binary_seconds"](timing) if change != "unchanged" else None
            return dict(profile=profile, change=change, trial=trial, seconds=elapsed, binary_seconds=final)

        try:
            if profile == "dev":
                command = ["cargo", "fast"]
                binary = target / "debug/lince"
                mode = "debug"
            else:
                subprocess.run(["cargo", "build", "--locked", "-p", "xtask"], check=True)
                command = [target / "debug/xtask", "release", "--desktop-only", "--target", triple]
                if profile == "cached-lto":
                    command.append("--cached")
                binary = target / triple / "release/lince"
                mode = "release"
            cold = build(command, "cold", 1)
            info = result / f"{profile}-identity.json"
            info.write_bytes(subprocess.check_output([binary, "--build-info"], timeout=30))
            subprocess.run(["bash", ".github/scripts/build-identity.sh", mode, info], check=True)
            (result / f"lince-{profile}").hardlink_to(binary)
            record(cold)
            for row in trials(command, binary, build, repetitions):
                record(row)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            failures[profile] = str(error)
            print(f"{profile} failed: {error}", flush=True)
            record()
    if failures:
        raise SystemExit("Some profiles failed, see summary.json")


def main():
    if not os.environ.get("LINCE_BUILD_ENVIRONMENT"):
        raise SystemExit("Use nix develop .#interface -c python3 -B .github/scripts/build-local.py")
    root = Path(__file__).resolve().parents[2]
    os.chdir(root)
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    (root / "target").mkdir(exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="binary-times-", dir=root / "target"))
    with tempfile.TemporaryDirectory(prefix="lince-build-") as directory:
        scratch = Path(directory)
        source = scratch / "src"
        source.mkdir()
        with subprocess.Popen(["git", "archive", revision], stdout=subprocess.PIPE) as archive:
            subprocess.run(["tar", "-x", "-C", source], stdin=archive.stdout, check=True)
            if archive.wait():
                raise SystemExit("Could not export the selected revision")
        os.environ.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
        os.environ.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
            path = scratch / key
            path.mkdir(mode=0o700)
            os.environ[key] = str(path)
        os.chdir(source)
        measure(output, revision)


if __name__ == "__main__":
    main()
