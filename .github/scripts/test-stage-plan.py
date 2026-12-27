from collections import Counter
import runpy
from pathlib import Path
from unittest.mock import patch


planner = runpy.run_path(str(Path(__file__).with_name("stage-plan.py")))
plan = planner["plan"]
with patch("subprocess.check_output", return_value=b"crates/xtask/src/ship.rs\0crates/xtask/src/main.rs\0") as diff:
    assert planner["selection"]("") == ["xtask"]
    diff.assert_called_once_with(["git", "diff", "--name-only", "-z", "HEAD^", "HEAD", "--", "crates"])
    assert planner["selection"]("store engine store") == ["store", "engine"]


def crate(name, count):
    return {
        "id": name, "name": name, "targets": [
            dict(name=name, kind=["lib"], test=True, doctest=True),
            dict(name="tool", kind=["bin"], test=True),
            dict(name="example", kind=["example"], test=False),
            *(dict(name=f"test{i}", kind=["test"], test=True) for i in range(count)),
        ]
    }


packages = [crate("engine", 165), crate("store", 84), crate("lince-compositor", 3),
            crate("lince-resources", 4), crate("lince-interface", 4)]
packages[3]["targets"].append(dict(name="techne", kind=["test"], test=True))
names = [p["name"] for p in packages]
meta = dict(workspace_members=names, packages=packages,
            resolve=dict(nodes=[dict(id=name, features=["default", "publication"]) for name in names]))
jobs = plan(meta, names, False)
assert jobs[0]["label"] == "clippy"
for package, count in zip(packages, (3, 2, 1, 1, 1), strict=True):
    name = package["name"]
    parts = [j for j in jobs if j["packages"] == name]
    assert len(parts) == count
    expected = "" if name == "lince-compositor" else f"{name}/publication"
    assert all(j["features"] == expected for j in parts)
    if name in ("lince-compositor", "lince-interface"):
        assert parts[0]["commands"] == [["test"]]
        continue
    commands = [args for j in parts for args in j["commands"]]
    flags = [arg for command in commands for arg in command]
    assert flags.count("--lib") == flags.count("--doc") == 1
    for kind in ("test", "example", "bin"):
        selected = Counter(command[i+1] for command in commands for i, arg in enumerate(command) if arg == f"--{kind}")
        expected = Counter(t["name"] for t in package["targets"] if kind in t["kind"] and t["name"] != "techne")
        assert expected == selected
assert plan(meta, [], False) == []
assert plan(meta, ["store"], True)[0]["label"] == "probe"
assert plan(meta, ["lince-resources"], True)[1]["commands"] == [["test"]]
packages[0]["targets"][3]["required-features"] = ["optional"]
assert plan(meta, ["engine"], False)[1]["commands"] == [["test"]]
try:
    plan(meta, ["missing"], False)
except ValueError:
    pass
else:
    raise AssertionError("Unknown packages must fail")
print("Stage planning checks passed")
