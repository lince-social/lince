"""Collect already linked test programs, dependencies and exact revision."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

root = Path(os.environ["CARGO_TARGET_DIR"]) / "geist-suite"
root.mkdir(exist_ok=True)
lib = root / "lib"
lib.mkdir(exist_ok=True)
manifest = {"revision": os.environ["GITHUB_SHA"], "programs": {}, "sha256": {}}
for line in Path(sys.argv[1]).read_text().splitlines():
    if not line.startswith("{"):
        continue
    obj = json.loads(line)
    if not obj.get("executable") or obj.get("reason") != "compiler-artifact":
        continue
    target = obj["target"]
    path = Path(obj["executable"])
    relative = Path(target["src_path"]).relative_to(Path.cwd())
    package = relative.parts[1]
    kind = target["kind"][0]
    if obj["profile"]["test"]:
        name = f"test-{package}-{target['name']}"
        if kind == "bin":
            continue
        # Keep the regular library tests and their optimized hardware cases
        # side by side, including when a single combined bundle was requested.
        if kind == "lib" and package == "laboratory" and "release" in path.parts:
            name = "test-laboratory-geist_host"
    elif target["name"] in {"lince", "lince-laboratory-worker", "lingua", "particle"}:
        name = target["name"]
        # Building the extra meters in a regular checkout links a release
        # worker too. Keep it separate from the regular harness worker.
        if (name == "lince-laboratory-worker" and "--measurements" not in sys.argv
                and "release" in path.parts):
            name = "lince-laboratory-worker-release"
        if name == "lince":
            if "ui" in obj["features"]:
                if "--placement-only" not in sys.argv:
                    path = root.parent / "lince-desktop"
            else:
                name = "lince-headless"
    else:
        continue
    manifest["programs"][name] = {"source": str(relative), "kind": kind,
                                  "profile": obj["profile"], "features": obj.get("features", [])}
    shutil.copy2(path,root / name)

required = {"lince-laboratory-worker", "test-laboratory-geist", "test-laboratory-geist_learning"}
if "--placement-only" in sys.argv:
    required = {"lince", "test-interface-lince_interface"}
    if set(manifest["programs"]) != required or any(
            item["profile"]["opt_level"] != "3" or item["profile"]["debug_assertions"]
            for item in manifest["programs"].values()):
        raise SystemExit("Expected only the release desktop and placement harness")
elif "--host-only" in sys.argv:
    required = {"test-laboratory-geist_host"}
    if set(manifest["programs"]) != required:
        raise SystemExit("Expected exactly the optimized host library")
    profile = manifest["programs"]["test-laboratory-geist_host"]["profile"]
    if profile["opt_level"] != "3" or profile["debug_assertions"]:
        raise SystemExit("Unoptimized host library")
elif "--measurements" in sys.argv:
    required.update({"test-laboratory-geist_timing", "test-laboratory-geist_allocations",
                     "test-laboratory-geist_seeds", "test-laboratory-geist_host", "test-cell-geist_dispatch"})
else:
    required.update({"test-laboratory-geist_contracts", "lingua", "particle", "lince", "lince-headless",
                     "test-cell-geist", "test-engine-karma_geist", "test-cell-geist_karma",
                     "test-engine-command_queries", "test-interface-geist_fixtures",
                     "test-cell-geist_coverage",
                     "test-karma-karma_occurrence", "test-simulation-karma_preview",
                     "test-store-workspace_definition_import"})
for expected in sorted(required):
    if expected not in manifest["programs"]:
        raise SystemExit(f"Missing program {expected}")

# Ship a private dynamic loader and exactly the libraries these executables
# linked against. Relocate only the extracted copies on non-FHS test hosts.
shutil.copy2(shutil.which("patchelf"), root / "patchelf")
for exe in root.iterdir():
    if not exe.is_file():
        continue
    links = subprocess.check_output(["ldd",str(exe)],text=True)
    for row in links.splitlines():
        if "not found" in row:
            raise SystemExit(row)
        name,sep,path = row.strip().partition(" => ")
        path = (path if sep else name).split(" (")[0]
        if path.startswith("/"):
            dest = lib / (name if sep else Path(path).name)
            if not dest.exists():
                shutil.copyfile(path,dest)
                dest.chmod(0o755)
# libxkbcommon loads rules as data, outside ldd's dependency graph.
# Materialize links as files so relocation never follows an absolute host path.
shutil.copytree("/usr/share/X11/xkb", root / "xkb", dirs_exist_ok=True)
for p in sorted(root.rglob("*")):
    if p.is_file() and p.name != "suite.json":
        with p.open("rb") as f:
            manifest["sha256"][str(p.relative_to(root))] = hashlib.file_digest(f,"sha256").hexdigest()
(root / "suite.json").write_text(json.dumps(manifest,indent=2))
