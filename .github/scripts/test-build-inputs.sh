#!/usr/bin/env bash
set -euo pipefail

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data"
export XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/runtime"
export RUNNER_TEMP="$scratch" GITHUB_OUTPUT="$scratch/output" GITHUB_STEP_SUMMARY="$scratch/summary"
export BUILD_TARGET=x86_64-unknown-linux-gnu GITHUB_REPOSITORY=example/lince
export GITHUB_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
mkdir -p "$scratch/.github/scripts" "$scratch/institute" "$scratch/runtime"
cp .github/scripts/{reuse-desktop,build-identity}.sh "$scratch/.github/scripts/"
python3 -IB .github/scripts/test-stage-plan.py
bash .github/scripts/test-linux-groups.sh
(
  cat > "$scratch/cargo" <<'MOCK'
#!/usr/bin/env bash
set -eu
[[ $HOME != "$RUNNER_TEMP" && $XDG_STATE_HOME == "$HOME/state" ]] || exit 2
[[ $LINCE_GEIST_TEST_WORKER == "${CARGO_TARGET_DIR:-$PWD/target}/debug/lince-interface" ]] || exit 2
echo "$*" >> "$STAGE_LOG"
[[ $2 == --doc ]]
MOCK
  chmod +x "$scratch/cargo"
  export PATH="$scratch:$PATH"
  export PACKAGES=lince-interface FEATURES=lince-interface/measure
  export COMMANDS='[["test","--lib"],["test","--doc"]]'
  export STAGE_LOG="$scratch/commands"
  if bash .github/scripts/stage-tests.sh > "$scratch/test-failure.log"; then exit 1; fi
  grep -q '^::error::cargo test failed' "$scratch/test-failure.log"
  for target in lib doc; do
    grep -qx "test --$target --no-fail-fast --locked -p lince-interface --features lince-interface/measure" "$STAGE_LOG"
  done
)
cp -R institute/packaging "$scratch/institute/"
python3 -B - <<'PYTHON'
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
from unittest.mock import patch

bench = runpy.run_path(".github/scripts/build-bench.py")
compare = bench["compare"]
baseline = dict(revision="test", cases={"edit": 3}, cpus=4, bytes=2**20,
                cold=100, edited=20, unchanged=1, tests=12)
trial = dict(baseline, cold=105, edited=22, tests=10)
output = io.StringIO()
compare({"dev-0": baseline, "dev-1": trial}, output)
assert "after 3 test passes" in output.getvalue()
output = io.StringIO()
compare({"release": dict(baseline, suite_ms={"edit": 710}), "release-cgu1": dict(trial, suite_ms={"edit": 650})}, output)
assert "0.833×" in output.getvalue() and "|release-cgu1|650.0|" in output.getvalue()
output = io.StringIO()
compare({"release": baseline, "cached-lto": dict(trial, initial_objects=10, retained_objects=7)}, output)
assert "retained 7 of 10 ThinLTO objects after the edit" in output.getvalue()
output = io.StringIO()
compare({"dev-0": baseline, "dev-1": dict(trial, revision="other")}, output)
assert "Incomparable inputs" in output.getvalue() and "finished" not in output.getvalue()
output = io.StringIO()
report = Path(os.environ["RUNNER_TEMP"]) / "cargo-timing.html"
unit = dict(name="engine", target="", sections=[["frontend", {"start": 0.1, "end": 4.6}],
                                                ["codegen", {"start": 4.6, "end": 12.6}]])
units = [unit, dict(unit, name="lince", target=" build-script", duration=1, sections=None),
         dict(unit, name="serde"), dict(unit, name="lince", target=' lince "bin"', duration=310)]
report.write_text("const UNIT_DATA = " + json.dumps(units) + ";")
frontend = bench["frontend_times"](report)
assert frontend == {"engine": 4.5}
assert bench["binary_seconds"](report) == 310
sample = dict(baseline, variant="release", trials=[8, 9, 10], peak_kib=500, cold_bin=70, edited_bin=18,
              initial_objects=0, retained_objects=0, frontend=frontend, suite_ms={"edit": 888})
averages = io.StringIO()
results = bench["aggregate"]([sample, dict(sample, cold=121, edited=12, cold_bin=83, peak_kib=900),
                              dict(sample, cold=103, edited=16, cold_bin=72)], 3, averages)
assert results["release"]["cold"] == 108 and results["release"]["edited"] == 16
assert results["release"]["peak_kib"] == 900 and results["release"]["tests"] == 9
assert "|3/3|100.0–121.0|12.0–20.0|75.0|18.0|" in averages.getvalue()
for different in [dict(sample, revision="other"), dict(sample, cpus=8), dict(sample, cases={})]:
    try:
        bench["aggregate"]([sample, different], 3, averages)
    except ValueError:
        pass
    else:
        raise AssertionError("Mixed unrelated builds")
compare({"dev-0": dict(baseline, frontend=frontend, peak_kib=4096),
         "dev-serial": dict(baseline, cold=125, edited=40)}, output)
assert "-20.0% cold and -50.0% after the edit" in output.getvalue() and "4 MiB" in output.getvalue()
assert "|dev-0|4.5|" in output.getvalue()

wrapper = "institute/packaging/rustc-workspace.sh"
def compiler(*args, jobs=None):
    env = dict(os.environ)
    env.pop("LINCE_RUSTC_FRONTEND_JOBS", None)
    if jobs:
        env["LINCE_RUSTC_FRONTEND_JOBS"] = jobs
    return subprocess.check_output([wrapper, "echo", *args], env=env, text=True).split()

assert compiler("-vV") == ["-vV"]
lib = ["--crate-type", "lib", "--emit=dep-info,metadata,link"]
for name in ("engine", "cell", "lince_cell_services", "lince_interface"):
    args = ["--crate-name", name, *lib]
    assert compiler(*args) == [*args, "-Zunstable-options", "--jobs-frontend=4", "-Zhigher-ranked-assumptions=yes"]
    assert compiler(*args, jobs="1") == [*args, "-Zhigher-ranked-assumptions=yes"]
    assert compiler(*args, "--jobs-frontend=2") == [*args, "--jobs-frontend=2", "-Zhigher-ranked-assumptions=yes"]
for args in (["--crate-name", "utils", *lib], ["--crate-name", "engine", *lib, "--test"],
             ["--crate-name", "engine", "--crate-type", "lib", "--emit=dep-info,metadata"],
             ["--crate-name", "lince_interface", "--crate-type", "bin", "--emit=link"]):
    assert compiler(*args) == [*args, "-Zhigher-ranked-assumptions=yes"]

source = Path(os.environ["RUNNER_TEMP"]) / "driver.rs"
binary = source.with_suffix(".bin")
original = Path("crates/driver-case/src/lib.rs").read_bytes()
source.write_bytes(original)
binary.write_bytes(original)
for code, error in [("pass", ValueError), ("raise SystemExit(1)", subprocess.CalledProcessError)]:
    try:
        bench["edited_build"]([sys.executable, "-c", code], binary, source)
    except error:
        pass
    else:
        raise AssertionError("Accepted a failed or stale build")
    assert source.read_bytes() == original
bench["edited_build"](["cp", source, binary], binary, source)
assert binary.read_bytes() != original and source.read_bytes() == original

local = runpy.run_path(".github/scripts/build-local.py")
edits = local["edits"]
inputs = {Path(name): Path(name).read_bytes() for name, _ in edits.values()}
for name, text in edits.values():
    assert inputs[Path(name)].count(text) == 1
root = Path.cwd()
os.chdir(os.environ["RUNNER_TEMP"])
for path, data in inputs.items():
    path.parent.mkdir(exist_ok=True, parents=True)
    path.write_bytes(data)

def compile_edit(command, change, trial):
    if change != "unchanged":
        binary.write_bytes(b"".join(path.read_bytes() for path in inputs))
    return dict(profile="dev", change=change, seconds=trial, binary_seconds=None)

compile_edit([], "initial", 0)
rows = list(local["trials"]([], binary, compile_edit, 3))
assert len(rows) == 12 and all(path.read_bytes() == data for path, data in inputs.items())
for group in local["summary"](rows)["dev"].values():
    assert group["samples"] == 3 and group["mean"] == 2
try:
    list(local["trials"]([], binary, lambda *_: {}, 1))
except ValueError as error:
    assert "missing edit" in str(error)
else:
    raise AssertionError("Accepted a stale executable")
assert all(path.read_bytes() == data for path, data in inputs.items())
os.chdir(root)

scratch = Path(os.environ["RUNNER_TEMP"])
(scratch / "lince-native-inputs").write_text("test")
triple = os.environ["BUILD_TARGET"]
for scope, roots in [("linux-checks-desktop", ["debug"]), ("linux-release", ["release", f"{triple}/release"])]:
    env = dict(CACHE_SCOPE=scope, CACHE_TARGET=triple, RUNNER_OS="Linux", RUNNER_ARCH="X64",
               GITHUB_OUTPUT=str(scratch / scope))
    with patch.dict(os.environ, env), patch("subprocess.check_output", return_value=b""):
        cache = runpy.run_path(".github/actions/rust-artifacts/inputs.py")
    for profile in roots:
        root = f"target/{profile}/build"
        assert root not in cache["dependencies"] and f"{root}/*" in cache["dependencies"]
        assert f"!{root}/lince" in cache["dependencies"] and f"{root}/lince" not in cache["workspace"]
        for name in ("engine", "wayland-backend", "wayland-client", "wayland-cursor"):
            assert f"!{root}/{name}" in cache["dependencies"] and f"{root}/{name}" in cache["workspace"]
        assert f"!{root}/serde" not in cache["dependencies"] and f"{root}/serde" not in cache["workspace"]
assert cache["workspace_packages"]([
    dict(name="transitive", source="registry", dependencies=["direct 0.2.0"]),
    dict(name="direct", source="registry", dependencies=["patched", "independent"]),
    dict(name="patched", dependencies=["direct"]),
    dict(name="independent", source="registry"),
]) == ["direct", "patched", "transitive"]
PYTHON
cd "$scratch"
mkdir -p lince/bin
printf '\177ELFapplication' > lince/bin/lince
printf '\177ELFworker' > lince/bin/lince-cad-brepkit
echo "$GITHUB_SHA" > lince/revision
jq -n --arg revision "$GITHUB_SHA" --arg target "$BUILD_TARGET" \
  '{revision:$revision,target:$target,version:"0.8.0",instrumented:false,profile:"release",opt_level:"3",optimized:true,
  features:{facade:true,ui:true,park:true,instinct:true}}' > lince/build-info.json
jq '.profile="debug" | .opt_level="0" | .optimized=false' lince/build-info.json > debug-build-info.json
bash .github/scripts/build-identity.sh debug debug-build-info.json
bash .github/scripts/build-identity.sh release lince/build-info.json
for mutation in '.instrumented=true' '.profile="debug"' '.opt_level="1"' 'del(.profile)' '.revision="other"' \
  '.target="aarch64-unknown-linux-gnu"' '.optimized=false' '.features.park=false' '.features.measure=true'; do
  jq "$mutation" lince/build-info.json > changed.json
  if bash .github/scripts/build-identity.sh release changed.json; then exit 1; fi
done
if bash .github/scripts/build-identity.sh debug lince/build-info.json; then exit 1; fi
package=lince-$BUILD_TARGET.tar.gz
tar -czf "$package" lince
sha256sum "$package" > "$package.sha256"
python3 -B - "$package" <<'PY'
import sys
import zipfile

with zipfile.ZipFile("release.zip", "w") as archive:
    archive.write(sys.argv[1])
    archive.write(sys.argv[1] + ".sha256")
with zipfile.ZipFile("debug.zip", "w") as archive:
    archive.write("lince/bin/lince", "lince")
    archive.write("debug-build-info.json")
PY
gh() {
  case "$2" in
    */workflows/*/runs\?*)
      jq -n --arg sha "${revision:-$GITHUB_SHA}" --arg repo "$GITHUB_REPOSITORY" \
        '{workflow_runs:[{id:42,head_sha:$sha,head_repository:{full_name:$repo},event:"workflow_dispatch"}]}'
      ;;
    */runs/42/artifacts\?*)
      jq -n --arg name "${name:?expected artifact name}" --arg hash "${hash:-$(sha256sum "$mode.zip" | cut -d ' ' -f1)}" \
        '{artifacts:[{id:7,expired:false,name:$name,digest:("sha256:"+$hash)}]}'
      ;;
    */artifacts/7/zip) cat "$mode.zip" ;;
    *) return 1 ;;
  esac
}
export -f gh
for mode in debug release; do
  bash .github/scripts/reuse-desktop.sh "$mode" --locate
  grep -qx run=42 "$GITHUB_OUTPUT"
  [[ ! -e target/debug/lince || $mode == release ]]
  : > "$GITHUB_OUTPUT"
  revision=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb bash .github/scripts/reuse-desktop.sh "$mode" --locate
  grep -qx found=false "$GITHUB_OUTPUT"
  : > "$GITHUB_OUTPUT"
  bash .github/scripts/reuse-desktop.sh "$mode" 42
  grep -qx found=true "$GITHUB_OUTPUT"
  : > "$GITHUB_OUTPUT"
  revision=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb bash .github/scripts/reuse-desktop.sh "$mode"
  grep -qx found=false "$GITHUB_OUTPUT"
  : > "$GITHUB_OUTPUT"
  if bash .github/scripts/reuse-desktop.sh "$mode" 41 > "$scratch/refused"; then exit 1; fi
  if hash=$(printf '%064d' 0) bash .github/scripts/reuse-desktop.sh "$mode" 42 > "$scratch/refused" 2>&1; then exit 1; fi
done
cmp lince/bin/lince target/debug/lince
cmp lince/bin/lince "target/$BUILD_TARGET/release/lince"
cmp lince/bin/lince-cad-brepkit "target/$BUILD_TARGET/release/lince-cad-brepkit"
echo "Build identity and artifact reuse checks passed"
