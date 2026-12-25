import json
import os
from pathlib import Path
import subprocess
import tomllib


SHARDS = {"engine": 3, "store": 2}
PROBES = {"store", "lince-stage", "lince-ecad", "lince-journal", "lince-worker", "lince-interface", "lince"}
ENGINE_SECONDS = {
    "trail_sources": 351, "social_request_flow": 332, "transfer_receipts": 124,
    "social_publication": 112, "transfer_evidence": 102, "contact_actions": 89,
    "demeter": 64, "map_geometry": 55, "mailbox": 41, "file_sync_lingua": 41,
    "enrolment": 40, "contact_share": 39,
}


def selection(requested):
    if requested.strip():
        return list(dict.fromkeys(requested.split()))
    base = subprocess.check_output(["git", "merge-base", "origin/main", "HEAD"], text=True).strip()
    changed = subprocess.check_output(["git", "diff", "--name-only", "-z", base, "HEAD", "--", "crates"])
    paths = [Path(os.fsdecode(name)) for name in changed.split(b"\0") if name]
    workspace = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]
    return [tomllib.loads(Path(member, "Cargo.toml").read_text())["package"]["name"]
            for member in workspace["members"] if any(p.is_relative_to(member) for p in paths)]


def partitions(package, tests, count):
    weights = ENGINE_SECONDS if package == "engine" else {}
    loads = [156 if package == "engine" else 30] + [0] * (count - 1)
    groups = [[] for _ in loads]
    for name in sorted(tests, key=lambda name: (-weights.get(name, 10), name)):
        i = min(range(count), key=loads.__getitem__)
        groups[i].append(name)
        loads[i] += weights.get(name, 10) + 4
    return [sorted(group) for group in groups]


def plan(meta, packages, long):
    members = set(meta["workspace_members"])
    crates = {p["name"]: p for p in meta["packages"] if p["id"] in members}
    unknown = set(packages) - crates.keys()
    if unknown:
        raise ValueError(f"Unknown workspace packages {sorted(unknown)}")
    resolved = {node["id"]: node["features"] for node in meta["resolve"]["nodes"]}

    def features(names):
        return ",".join(f"{name}/{feature}" for name in names if name != "lince-compositor"
                        for feature in sorted(resolved[crates[name]["id"]]) if feature != "default")

    def job(label, names, commands):
        return dict(label=label, packages=" ".join(names), features=features(names), commands=commands)

    if not packages:
        return []
    if long and len(packages) == 1 and packages[0] in PROBES:
        return [job("probe", packages, [])]

    jobs = [job("clippy", packages, [])]
    together = []
    for name in packages:
        targets = crates[name]["targets"]
        tests = [t["name"] for t in targets if "test" in t["kind"] and t["test"]]
        count = SHARDS.get(name, 1)
        if name == "lince-compositor":
            jobs.append(job(name, [name], [["test"]]))
        elif name == "lince-resources" and not long:
            args = ["test", "--lib"]
            for target in targets:
                for kind in ("bin", "example", "test"):
                    if kind in target["kind"] and target["name"] != "ergon":
                        args.extend([f"--{kind}", target["name"]])
            jobs.append(job(name, [name], [args, ["test", "--doc"]]))
            print("::notice::Select the long lince-resources suite to include ergon")
        elif count > 1 and len(tests) >= count and not any(t.get("required-features") for t in targets):
            for index, group in enumerate(partitions(name, tests, count)):
                args = ["test"]
                commands = [args]
                if index == 0:
                    for target in targets:
                        if "lib" in target["kind"]:
                            if target["test"]:
                                args.append("--lib")
                            if target["doctest"]:
                                commands.append(["test", "--doc"])
                        elif "bin" in target["kind"] and target["test"]:
                            args.extend(["--bin", target["name"]])
                        elif "example" in target["kind"]:
                            if target["test"]:
                                args.extend(["--example", target["name"]])
                            else:
                                commands.append(["build", "--example", target["name"]])
                for test in group:
                    args.extend(["--test", test])
                jobs.append(job(f"{name} {index + 1}/{count}", [name], commands))
        else:
            together.append(name)
    if together:
        jobs.append(job("tests", together, [["test"]]))
    return jobs


if __name__ == "__main__":
    selected = selection(os.environ["REQUESTED"])
    jobs = []
    if selected:
        data = subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1",
                                        "--filter-platform", "x86_64-unknown-linux-gnu"])
        jobs = plan(json.loads(data), selected, os.environ["LONG_TESTS"] == "true")
    for entry in jobs:
        print(entry["label"], entry["packages"], sum(args.count("--test") for args in entry["commands"]))
        entry["commands"] = json.dumps(entry["commands"], separators=(",", ":"))
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"active={'true' if jobs else 'false'}", file=output)
        print(f"matrix={json.dumps({'include': jobs}, separators=(',', ':'))}", file=output)
