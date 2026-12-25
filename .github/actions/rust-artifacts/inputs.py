import hashlib
import json
import os
from collections import defaultdict
from pathlib import Path
import subprocess
import tomllib


def snapshot(root, inputs, worker=None):
    paths = subprocess.check_output(
        ["git", "ls-files", "-z", "--", *inputs],
        cwd=root,
    ).split(b"\0")
    entries = {}
    directories = {}
    for raw in paths:
        if not raw:
            continue
        name = os.fsdecode(raw)
        if worker and name.startswith("crates/laboratory/cad-workers/") and not name.startswith(worker):
            continue
        path = root / name
        if path.is_symlink() or not path.is_file():
            continue
        if path.resolve() != path:
            continue
        stat = path.stat()
        identity = [hashlib.sha256(path.read_bytes()).hexdigest(), stat.st_mode]
        entries[name] = {"identity": identity, "mtime": stat.st_mtime_ns}
        for parent in path.relative_to(root).parents:
            if parent != Path("."):
                directories.setdefault(str(parent), []).append([name, identity])
    for name, contents in directories.items():
        identity = hashlib.sha256(json.dumps(sorted(contents)).encode()).hexdigest()
        entries[name] = {
            "identity": [identity, (root / name).stat().st_mode],
            "mtime": (root / name).stat().st_mtime_ns,
        }
    return entries


def emit(name, lines):
    delimiter = f"RUST_CACHE_{name.upper().replace('-', '_')}"
    print(f"{name}<<{delimiter}", *lines, delimiter, sep="\n", file=output)


def workspace_packages(packages):
    dependents = defaultdict(set)
    local = set()
    for package in packages:
        name = package["name"]
        if "source" not in package:
            local.add(name)
        for dependency in package.get("dependencies", []):
            dependents[dependency.split()[0]].add(name)
    pending = list(local)
    while pending:
        added = dependents[pending.pop()] - local
        local.update(added)
        pending.extend(added)
    return sorted(local)


scope = os.environ["CACHE_SCOPE"]
target = os.environ["CACHE_TARGET"]
cad = scope == "linux-cad"
release = cad or scope == "linux-release"
profile = "release" if release else "debug"
directory = "target/cad" if cad else "target"
lockfile = Path("crates/laboratory/cad-workers/brepkit/Cargo.lock" if cad else "Cargo.lock")
packages = workspace_packages(tomllib.loads(lockfile.read_text())["package"])
native = Path(os.environ["RUNNER_TEMP"]) / "lince-native-inputs"
manifest = tomllib.loads(Path("Cargo.toml").read_text())
if cad:
    related = [member for member in manifest["workspace"]["members"]
               if tomllib.loads(Path(member, "Cargo.toml").read_text())["package"]["name"] in packages]
    sources = snapshot(Path.cwd(), ["Cargo.toml", *related], f"{lockfile.parent}/")
else:
    inputs = [
        "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE", ".cargo", "crates",
        "institute/assets", "institute/packaging", "institute/trails/Lince.lingua",
        "institute/trails/ergon/hephaestus/computer-science/programming-languages-and-implementation/lingua",
    ]
    sources = snapshot(Path.cwd(), inputs)
profiles = tomllib.loads((lockfile.parent / "Cargo.toml").read_text()).get("profile", {})
profile_key = "release" if release else "dev"
flags = (
    "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_INCREMENTAL",
    "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CC", "CXX", "CFLAGS", "CXXFLAGS",
)
settings = tomllib.loads(Path(".cargo/config.toml").read_text())
settings.pop("alias", None)
files = ["rust-toolchain.toml", ".github/actions/linux-build/action.yml", "institute/packaging/rustc-workspace.sh"]
configuration = {
    "compiler": subprocess.check_output(["rustc", "-vV"]).decode(),
    "flags": {key: os.environ.get(key) for key in flags}
             | {key: value for key, value in os.environ.items()
                if key.startswith(f"CARGO_PROFILE_{profile_key.upper()}_") and
                not (key in ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG") and value == "0")},
    "settings": settings,
    "profile": profiles.get(profile_key, {}),
    "native": hashlib.sha256(native.read_bytes()).hexdigest(),
    "files": {name: hashlib.sha256(Path(name).read_bytes()).hexdigest() for name in files},
}
compatible = hashlib.sha256(json.dumps(configuration, sort_keys=True).encode()).hexdigest()
lock = hashlib.sha256(lockfile.read_bytes()).hexdigest()
identities = {name: entry["identity"] for name, entry in sources.items()}
revision = hashlib.sha256(json.dumps(identities, sort_keys=True).encode()).hexdigest()
prefix = f'rust-v4-{os.environ["RUNNER_OS"]}-{os.environ["RUNNER_ARCH"]}-{scope}-{target}-{compatible}'

dependencies = ["~/.cargo/registry/cache", "~/.cargo/registry/index", "~/.cargo/git/db"]
workspace = [f"{directory}/ci-source-cache.json"]
if cad:
    workspace.append(f"{directory}/{target}/{profile}/lince-cad-brepkit")
roots = [f"{directory}/{profile}/build"]
if release:
    roots.append(f"{directory}/{target}/{profile}/build")
for root in roots:
    dependencies.append(root if cad else f"{root}/*")
    for name in packages:
        path = f"{root}/{name}"
        dependencies.append(f"!{path}")
        if cad or name != "lince":
            workspace.append(path)

pending = native.with_name("lince-source-snapshot.json")
pending.write_text(json.dumps(sources), encoding="utf-8")
with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
    print(f"dependency-key={prefix}-deps-{lock}", file=output)
    print(f"dependency-prefix={prefix}-deps-", file=output)
    print(f"workspace-key={prefix}-local-{lock}-{revision}", file=output)
    print(f"workspace-prefix={prefix}-local-{lock}-{revision if cad else ''}", file=output)
    print(f"state={workspace[0]}", file=output)
    emit("dependencies", dependencies)
    emit("workspace", workspace)
