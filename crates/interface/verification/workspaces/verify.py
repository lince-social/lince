import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
CASES = HERE.parents[1] / "cases"
EXERCISES = {
    "Earth": ("Spatial position", "32 / 32*Stonehenge*", ["Next"], "01 / 32*Observable Universe*"),
    "Geist": ("Geist status", "Start with Try rule*", ["Try rule"], "Controller comparison*"),
    "Ailuros": (None, "Pass target", ["Pass target"], "Clear target"),
    "Village": ("Passage", "*600 mm*", ["Widen door"], "*1100 mm*"),
    "Matter": ("Beam result", "0°*10 N*", ["Rotate 45°"], "45°*10 N*"),
    "Motion": ("Jump", "Frame 30*", ["Landing"], "Frame 4*"),
    "Studio": ("Connections", "*Revision 0*", ["Bind lamp", "Save Castle"], "*Revision 1*"),
    "Desk": ("Task query", "Open repairs 0*", ["Set repair"], "Open repairs 1*"),
    "Commons": ("Order forecast", "120 / 120*day 10*", ["Delay 8 days"], "40 / 120*day 18*"),
    "Showoff": ("Repair tour", "Stop 1*Earth*", ["Next stop"], "Stop 2*Village*"),
}
GROUPS = {"Earth": "", "Geist": "Geist studio", "Ailuros": "Ailuros workbench"}


def independent_copies(name):
    label, original, actions, changed = EXERCISES[name]
    practice = name not in GROUPS
    group = GROUPS.get(name, "Practice bench")
    scope = f' in "{group}"' if group else ""

    def button(action):
        return f'click button "{action}"{scope}'

    def read(value):
        if label is None:
            return f'wait for button "{value}"{scope}'
        if name=="Earth":
            return f'click button "Earth settings"\nwait for label "{label}" value "{value}"'
        return f'wait for label "{label}"{scope if practice else ""} value "{value}"'

    leave = ["settle 0.5", "edit off"]
    if practice:
        leave.append("camera 0 0 zoom 1.15")
    edit = ["edit on", 'wait for group "Edit panel"']
    create = [
        *edit,
        'click button "Sand store"',
        'click field "Filter Sand store"',
        "key Ctrl+A",
        f'type "{name}.sandbox"',
        f'wait for button "Preview {name}"',
        f'wait for button "Add {name} to my workspaces"',
        f'click button "Add {name} to my workspaces"',
        *leave,
        read(original),
    ]
    change = [*(button(action) for action in actions), read(changed)]
    switch = [*edit, 'click button "Workspaces"', f'click button "{name}"', *leave]
    steps = [
        f"case independent_{name.lower()}",
        "tags workspace",
        "output 1600x1000" if practice else "output 1920x1200",
        "timeout 180",
        "patience 15",
        f'data "pairs-{name.lower()}"',
        *create,
        *change,
        *create,
    ]
    if practice:
        steps.extend([
            *change,
            button("Undo"), read(original),
            button("Redo"), read(changed),
            button("Reset"), read(original),
        ])
    steps.extend([*switch, read(changed), *switch, read(original), "tree"])
    return "\n".join(steps) + "\n"


def cases(output):
    yield HERE / "shelf.case"
    for name in EXERCISES:
        stem = "ailuros-sandbox" if name == "Ailuros" else name.lower() + "-workspace"
        yield CASES / (stem + ".case")
        yield CASES / (stem + "-reopen.case")
        pair = output / ("independent-" + name.lower() + ".case")
        pair.write_text(independent_copies(name))
        yield pair
    yield CASES / "showoff-index.case"
    yield CASES / "showoff-directions.case"
    yield HERE / "handoff.case"
    yield HERE / "handoff-reopen.case"


def main():
    parser = argparse.ArgumentParser(description="Run the workspace shelf in an isolated Lince desktop.")
    parser.add_argument("desktop", nargs="?", type=Path, default=ROOT / "target/debug/lince")
    args = parser.parse_args()
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="workspace-checks.", dir=target))
    checks = list(cases(output))
    print(f"Running {len(checks)} workspace checks in {output}", flush=True)
    report = output / "report.json"
    with tempfile.TemporaryDirectory(prefix="lince-desktop-") as scratch:
        env = os.environ.copy()
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
                    "XDG_STATE_HOME", "XDG_RUNTIME_DIR", "TMPDIR"):
            directory = Path(scratch) / key
            directory.mkdir(mode=0o700)
            env[key] = str(directory)
        command = [args.desktop.resolve(), "drive", "--host", "headless",
                   "--report", report, "--pictures", output / "pictures", *checks]
        with (output / "driver.log").open("w") as log:
            result = subprocess.run(command, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT)
    if not report.is_file():
        raise SystemExit(f"Missing report. See {output / 'driver.log'}")
    data = json.loads(report.read_text())
    for case in data["cases"]:
        if not case["passed"]:
            print(case["case"], (case.get("failure") or {}).get("reason", "failed"))
    print(f"{data['passed']} of {len(checks)} checks passed")
    if result.returncode or data["passed"] != len(checks):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
