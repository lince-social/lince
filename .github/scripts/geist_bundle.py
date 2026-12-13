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
    elif target["name"] in {"lince", "lince-laboratory-worker", "lingua", "particle"}:
        name = target["name"]
    else:
        continue
    manifest["programs"][name] = {"source": str(relative), "kind": kind,
                                  "profile": obj["profile"], "features": obj.get("features", [])}
    shutil.copy2(path,root / name)

required = ("test-mobile-lince_mobile",) if "--mobile-only" in sys.argv[2:] else ("test-laboratory-geist_plan","lingua","particle","lince","lince-laboratory-worker","test-laboratory-geist","test-cell-geist","test-engine-karma_geist")
for expected in required:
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
