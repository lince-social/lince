import hashlib
import json
import os
from pathlib import Path
import subprocess
import tomllib


def snapshot(root):
    paths = subprocess.check_output(
        [
            "git", "ls-files", "-z", "--", "Cargo.toml", "Cargo.lock",
            "rust-toolchain.toml", "LICENSE", ".cargo", "crates",
            "institute/assets", "institute/packaging", "institute/trails/Lince.lingua",
            "institute/trails/ergon/hephaestus/computer-science/programming-languages-and-implementation/lingua",
        ],
        cwd=root,
    ).split(b"\0")
    entries = {}
    directories = {}
    for raw in paths:
        if not raw:
            continue
        name = os.fsdecode(raw)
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


scope = os.environ["CACHE_SCOPE"]
target = os.environ["CACHE_TARGET"]
cad = scope == "linux-cad"
release = cad or scope == "linux-release"
profile = "release" if release else "debug"
directory = "target/cad" if cad else "target"
lockfile = Path("crates/laboratory/cad-workers/brepkit/Cargo.lock" if cad else "Cargo.lock")
packages = sorted({p["name"] for p in tomllib.loads(lockfile.read_text())["package"] if "source" not in p})
native = Path(os.environ["RUNNER_TEMP"]) / "lince-native-inputs"
sources = snapshot(Path.cwd())
profiles = tomllib.loads(Path("Cargo.toml").read_text())["profile"]
profile_key = "release" if release else "dev"
flags = (
    "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_INCREMENTAL",
    "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CC", "CXX", "CFLAGS", "CXXFLAGS",
)
files = [
    ".cargo/config.toml", "rust-toolchain.toml",
    ".github/actions/linux-build/action.yml", ".github/actions/rust-artifacts/inputs.py",
]
configuration = {
    "compiler": subprocess.check_output(["rustc", "-vV"]).decode(),
    "flags": {key: os.environ.get(key) for key in flags}
             | {key: value for key, value in os.environ.items()
                if key.startswith(f"CARGO_PROFILE_{profile_key.upper()}_") and
                not (key in ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG") and value == "0")},
    "profile": profiles[profile_key],
    "native": hashlib.sha256(native.read_bytes()).hexdigest(),
    "files": {name: hashlib.sha256(Path(name).read_bytes()).hexdigest() for name in files},
}
compatible = hashlib.sha256(json.dumps(configuration, sort_keys=True).encode()).hexdigest()
lock = hashlib.sha256(lockfile.read_bytes()).hexdigest()
if cad:
    members = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["members"]
    related = tuple(f"{member}/" for member in members
                    if tomllib.loads(Path(member, "Cargo.toml").read_text())["package"]["name"] in packages)
    worker = f"{lockfile.parent}/"
    sources = {name: value for name, value in sources.items()
               if name == "Cargo.toml" or name.startswith(worker) or
               (name.startswith(related) and not name.startswith("crates/laboratory/cad-workers/"))}
identities = {name: entry["identity"] for name, entry in sources.items()}
revision = hashlib.sha256(json.dumps(identities, sort_keys=True).encode()).hexdigest()
prefix = f'rust-v4-{os.environ["RUNNER_OS"]}-{os.environ["RUNNER_ARCH"]}-{scope}-{target}-{compatible}'

dependencies = ["~/.cargo/registry/cache", "~/.cargo/registry/index", "~/.cargo/git/db"]
workspace = [f"{directory}/ci-source-cache.json"]
roots = [f"{directory}/{profile}/build"]
if release:
    roots.append(f"{directory}/{target}/{profile}/build")
for root in roots:
    dependencies.append(root)
    for name in packages:
        path = f"{root}/{name}"
        dependencies.append(f"!{path}")
        workspace.append(path)
    for name in ("lince", "lince-cad-brepkit"):
        binary = name.replace("-", "_")
        workspace.append(f"!{root}/{name}/*/out/{binary}-*")
        if binary != name:
            workspace.append(f"!{root}/{name}/*/out/{name}-*")

pending = native.with_name("lince-source-snapshot.json")
pending.write_text(json.dumps(sources), encoding="utf-8")
with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
    print(f"dependency-key={prefix}-deps-{lock}", file=output)
    print(f"dependency-prefix={prefix}-deps-", file=output)
    print(f"workspace-key={prefix}-local-{lock}-{revision}", file=output)
    print(f"workspace-prefix={prefix}-local-{lock}-", file=output)
    print(f"state={workspace[0]}", file=output)
    emit("dependencies", dependencies)
    emit("workspace", workspace)
