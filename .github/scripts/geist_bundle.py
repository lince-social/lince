"""Collect already linked test programs, dependencies and exact revision."""
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys

root = Path(os.environ["CARGO_TARGET_DIR"]) / "geist-suite"
root.mkdir(exist_ok=True)
lib = root / "lib"
lib.mkdir(exist_ok=True)
manifest = {"revision": os.environ["GITHUB_SHA"], "programs": {}, "sha256": {}}
rlibs = {}
for line in Path(sys.argv[1]).read_text().splitlines():
    if not line.startswith("{"):
        continue
    obj = json.loads(line)
    if obj.get("reason") == "compiler-artifact":
        for file in obj["filenames"]:
            if file.endswith(".rlib"):
                rlibs[obj["target"]["name"]] = file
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
    elif target["name"] in {"lince", "lince-laboratory-worker", "lingua", "particle"}:
        name = target["name"]
    else:
        continue
    manifest["programs"][name] = {"source": str(relative), "kind": kind}
    shutil.copy2(path,root / name)

# Compile the same joined Rust examples as stage 16 directly from stdin.
# rustc and cargo are restricted to the Actions job, never the local runner.
if os.environ.get("GITHUB_ACTIONS") != "true":
    raise SystemExit("Build the bundle on Actions")
sources = sorted(Path("institute/trails/geist").glob("[0-9][0-9]-*.lingua"))
if [p.name[:2] for p in sources] != [f"{n:02}" for n in range(1, 17)]:
    raise SystemExit("Incomplete Geist plan")
modules = []
for path in sources:
    code = "\n".join(re.findall(r"^`{3}rust\n(.*?)^`{3}$", path.read_text(), re.M | re.S))
    if "#[test]" not in code:
        raise SystemExit(f"Missing reference test in {path}")
    modules.append("mod g" + path.name[:2] + " {\n" + code + "\n}")
arguments = ["-Ldependency=" + path for path in sorted({str(Path(f).parent) for f in rlibs.values()})]
for name in ("geist", "lince_journal", "lince_scene", "lince_kernel", "lince_karma"):
    arguments.extend(["--extern", name + "=" + rlibs[name]])
subprocess.run(["rustc", "--edition=2024", "--test", "-Dwarnings", "--crate-name", "examples",
                *arguments, "-o", root / "test-plan-examples", "-"],
               input="\n".join(modules), check=True, text=True)
manifest["programs"]["test-plan-examples"] = {"source":"institute/trails/Geist.lingua","kind":"test"}

for expected in ("lingua","particle","lince","lince-laboratory-worker","test-laboratory-geist","test-cell-geist","test-engine-karma_geist"):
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
for p in sorted(root.rglob("*")):
    if p.is_file() and p.name != "suite.json":
        with p.open("rb") as f:
            manifest["sha256"][str(p.relative_to(root))] = hashlib.file_digest(f,"sha256").hexdigest()
(root / "suite.json").write_text(json.dumps(manifest,indent=2))
