#!/usr/bin/env python3
"""Ailuros Authoring, "Wire the new crates into the root Cargo workspace and the relevant
application and test targets. Check the resolved graph with `cargo metadata`."

Reads the output of

    cargo metadata --locked --format-version 1 --features lince/instinct,lince/park,lince/facade

(the features the packaged application is built with, `cargo xtask release`) on stdin, or
runs it, and checks the resolved graph against the plan's "Rust ownership and dependencies":

1. The two new crates are workspace members, and every workspace crate that depends on one of
   them, or is one, runs in a group of `.github/workflows/ailuros.yml`; the application itself is
   retested as it is packaged (that workflow's `installed` job, `.github/ailuros-installed.sh`).
2. The application (`lince`, default features) reaches the interface, the project session, the
   package, the device crate and the worker through normal dependencies: they are in the build a
   builder installs.
3. The package depends on no UI, device, solver or session crate; neither new crate depends on the
   interface or the Laboratory; the domain crates build without the Project Castle (no edge to
   the interface).
4. The installed build carries no measurement flag, no audit allocator and no virtual clock.

Only normal and build edges count: a dev-dependency is a test's, never the installed build's.
`--self-test` first proves each rule fails on a graph that breaks it.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github" / "workflows" / "ailuros.yml"

NEW = ["lince-ailuros-package", "lince-ailuros-project"]
APPLICATION = "lince"
# What the application must carry for a builder to reach Ailuros from the installed interface.
APPLICATION_REACHES = [
    "lince-interface",
    "lince-ailuros-project",
    "lince-ailuros-package",
    "lince-ailuros",
    "lince-worker",
    "brepkit-operations",
]
UI = ["lince-interface", "lince-content", "lince-controls", "lince-workspace", "lince-components",
      "lince-stage", "lince-compositor"]
DEVICE = ["lince-ailuros", "lince-karma", "lince-firmware-build"]
SOLVER = ["lince-network-solver", "lince-mixed-signal", "lince-kernel", "lince-dynamics"]
SESSION = ["lince-ailuros-project"]
# "Keep this crate independent of UI, device, solver and project session code." "A package reader
# has no dependency on the installer." "Neither proposed crate may depend on the interface or
# Laboratory."
FORBIDDEN = {
    "lince-ailuros-package": UI + DEVICE + SOLVER + SESSION + ["lince-laboratory"],
    "lince-ailuros-project": ["lince-interface", "lince-laboratory"],
}
# "Domain crates must build without the Project Castle."
DOMAIN = ["lince-ecad", "lince-network-solver", "lince-network-instruments", "lince-mixed-signal",
          "lince-kernel", "lince-dynamics", "lince-scene", "lince-journal", "lince-worker",
          "lince-ailuros", "lince-ailuros-package", "lince-ailuros-project"]
# Flags the installed build never carries: the measurement and audit builds, and the driver's
# virtual clock. `cargo metadata` unifies the features dev-dependencies ask for (tests enable
# `lince-instrumentation/measure` and `lince-wire/test-clock`), so a flag is checked where the
# product decides it: on the application, on the interface, and on every crate their own `measure`
# feature forwards to ([`measured`]).
OFF_ON = {
    "lince-laboratory": {"cad-comparison"},
    "lince": {"measure", "heap-audit", "jemalloc"},
    "lince-interface": {"measure", "heap-audit", "jemalloc", "test-clock", "placement-test"},
}


def measured(packages, names):
    """The packages the `measure` features of `names` forward to (`dep/measure`, `dep?/measure`)."""
    out = set()
    for package in packages.values():
        if package["name"] not in names:
            continue
        keys = {d.get("rename") or d["name"]: d["name"] for d in package.get("dependencies", [])}
        for entry in package.get("features", {}).get("measure", []):
            dep, _, flag = entry.partition("/")
            if flag == "measure":
                out.add(keys.get(dep.rstrip("?"), dep.rstrip("?")))
    return out


def normal(dep):
    return any(k.get("kind") in (None, "build") for k in dep.get("dep_kinds", []))


def check(metadata, workflow_text):
    """Every broken rule, in words; empty when the graph holds."""
    broken = []
    packages = {p["id"]: p for p in metadata["packages"]}
    members = {packages[i]["name"]: i for i in metadata["workspace_members"]}
    nodes = {n["id"]: n for n in (metadata.get("resolve") or {}).get("nodes", [])}
    if not nodes:
        return ["the metadata has no resolved graph (run cargo metadata without --no-deps)"]

    def known(name, why):
        if name not in members:
            broken.append(f"{name} ({why}) is not a workspace member")
            return False
        return True

    reach_cache = {}

    def reaches(name):
        if name in reach_cache:
            return reach_cache[name]
        seen, stack = set(), [members[name]]
        while stack:
            node = nodes.get(stack.pop())
            if node is None:
                continue
            for dep in node.get("deps", []):
                if normal(dep) and dep["pkg"] not in seen:
                    seen.add(dep["pkg"])
                    stack.append(dep["pkg"])
        found = {packages[i]["name"] for i in seen}
        reach_cache[name] = found
        return found

    # 1. Members, and every crate of the new graph in a test group.
    grouped = set(re.findall(r"\b(?:lince-[a-z0-9-]+|engine|lingua)\b", workflow_text))
    for name in NEW:
        known(name, "a new crate")
    for name in sorted(members):
        if name == APPLICATION:
            continue
        uses = name in NEW or reaches(name) & set(NEW)
        if uses and name not in grouped:
            broken.append(f"{name} uses the new crates but runs in no group of ailuros.yml")
    if "ailuros-installed.sh" not in workflow_text:
        broken.append("ailuros.yml does not retest the packaged application (ailuros-installed.sh)")

    # 2. The application carries what a builder reaches.
    if known(APPLICATION, "the application"):
        carried = reaches(APPLICATION)
        for name in APPLICATION_REACHES:
            if name not in carried:
                broken.append(f"the application does not build {name}")

    # 3. The dependency rules.
    for name, forbidden in FORBIDDEN.items():
        if known(name, "a new crate"):
            for bad in sorted(reaches(name) & set(forbidden)):
                broken.append(f"{name} depends on {bad}")
    for name in DOMAIN:
        if known(name, "a domain crate") and "lince-interface" in reaches(name):
            broken.append(f"{name} depends on lince-interface: it must build without the Castle")

    # 4. The installed build's flags.
    off = {name: set(flags) for name, flags in OFF_ON.items()}
    for name in measured(packages, set(OFF_ON)):
        off.setdefault(name, set()).add("measure")
    for id_, node in nodes.items():
        name = packages[id_]["name"]
        features = set(node.get("features", []))
        for flag in sorted(features & off.get(name, set())):
            broken.append(f"{name} is built with `{flag}`")
    return broken


def graph(edges, features=None, members=None, declared=None):
    """A synthetic metadata document: `edges` maps a name to its normal dependencies, `features`
    a name to its resolved features, `declared` a name to its `[features]` table."""
    names = sorted(set(edges) | {d for ds in edges.values() for d in ds})
    ids = {n: f"path+file:///{n}#0.8.0" for n in names}
    return {
        "packages": [
            {
                "id": ids[n],
                "name": n,
                "dependencies": [{"name": d, "rename": None} for d in edges.get(n, [])],
                "features": (declared or {}).get(n, {}),
            }
            for n in names
        ],
        "workspace_members": [ids[n] for n in (members or names)],
        "resolve": {"nodes": [
            {
                "id": ids[n],
                "deps": [{"pkg": ids[d], "dep_kinds": [{"kind": None}]} for d in edges.get(n, [])],
                "features": sorted((features or {}).get(n, [])),
            }
            for n in names
        ]},
    }


def self_test():
    whole = {name: [] for name in DOMAIN}
    whole.update({
        "lince": ["lince-interface"],
        "lince-interface": ["lince-ailuros-project", "lince-ailuros", "lince-worker", "brepkit-operations"],
        "brepkit-operations": [],
        "lince-ailuros-project": ["lince-ailuros-package"],
    })
    workflow = "lince-interface lince-ailuros-project lince-ailuros-package ailuros-installed.sh"
    assert check(graph(whole), workflow) == [], check(graph(whole), workflow)
    # A test's own flag on a crate the product never measures is not the product's.
    tested = check(graph(whole, {"lince-worker": ["measure"]}), workflow)
    assert tested == [], tested
    cases = {
        "the package depends on a UI crate": (
            {**whole, "lince-ailuros-package": ["lince-content"], "lince-content": []}, {}, workflow,
            "lince-ailuros-package depends on lince-content"),
        "the session depends on the Laboratory": (
            {**whole, "lince-ailuros-project": ["lince-ailuros-package", "lince-laboratory"],
             "lince-laboratory": []}, {}, workflow,
            "lince-ailuros-project depends on lince-laboratory"),
        "a domain crate depends on the interface": (
            {**whole, "lince-worker": ["lince-interface"]}, {}, workflow,
            "lince-worker depends on lince-interface: it must build without the Castle"),
        "the desktop lacks built-in CAD": (
            {**whole, "lince-interface": ["lince-ailuros-project", "lince-ailuros", "lince-worker"]}, {}, workflow,
            "the application does not build brepkit-operations"),
        "the application lacks the session": (
            {**whole, "lince-interface": ["lince-ailuros", "lince-worker"]}, {}, workflow,
            "the application does not build lince-ailuros-project"),
        "the application includes the comparison adapter": (
            {**whole, "lince-laboratory": []}, {"lince-laboratory": ["cad-comparison"]}, workflow,
            "lince-laboratory is built with `cad-comparison`"),
        "the interface is built with measure": (
            whole, {"lince-interface": ["measure"]}, workflow,
            "lince-interface is built with `measure`"),
        "the interface is built with the virtual clock": (
            whole, {"lince-interface": ["test-clock"]}, workflow,
            "lince-interface is built with `test-clock`"),
        "a crate the application's measure forwards to is built with it": (
            {**whole, "lince-interface": [*whole["lince-interface"], "lince-content"],
             "lince-content": []},
            {"lince-content": ["measure"]}, workflow,
            "lince-content is built with `measure`"),
        "a user of the new crates runs in no group": (
            whole, {}, "lince-ailuros-project lince-ailuros-package ailuros-installed.sh",
            "lince-interface uses the new crates but runs in no group of ailuros.yml"),
        "the packaged application is not retested": (
            whole, {}, "lince-interface lince-ailuros-project lince-ailuros-package",
            "ailuros.yml does not retest the packaged application (ailuros-installed.sh)"),
    }
    declared = {"lince-interface": {"measure": ["lince-content/measure"]}}
    for what, (edges, features, text, expected) in cases.items():
        found = check(graph(edges, features, declared=declared), text)
        assert expected in found, f"{what}: expected “{expected}”, found {found}"
    missing = check(graph(whole, members=[n for n in whole if n != "lince-ailuros-package"]), workflow)
    assert "lince-ailuros-package (a new crate) is not a workspace member" in missing, missing
    print(f"self-test: {len(cases) + 2} graphs, each rule refuses the graph that breaks it")


def main():
    if "--self-test" in sys.argv[1:]:
        self_test()
        return 0
    if sys.stdin.isatty() or "--run" in sys.argv[1:]:
        text = subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version", "1",
             "--features", "lince/instinct,lince/park,lince/facade"],
            cwd=ROOT, check=True, capture_output=True, text=True,
        ).stdout
    else:
        text = sys.stdin.read()
    broken = check(json.loads(text), WORKFLOW.read_text())
    for line in broken:
        print(f"ailuros-graph: {line}", file=sys.stderr)
    if broken:
        return 1
    print("ailuros-graph: the resolved graph holds every rule")
    return 0


if __name__ == "__main__":
    sys.exit(main())
