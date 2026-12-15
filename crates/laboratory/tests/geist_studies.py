"""Run each Laboratory example, then reopen it in a second desktop process."""
import argparse
import json
from pathlib import Path
import runpy
import subprocess
import tempfile

# The learning examples compare against the original reference, even for a
# candidate that failed. Saving its evidence is distinct from promoting it.
STUDIES = (
    ("visit", "Welcome", "Welcome · 1 push*"),
    ("hillside", "Hillside", "Hillside · *"),
    ("furnished", "Furnished hillside", "Furnished hillside · *"),
    ("bridge", "Bridge", "Bridge · *"),
    ("clock", "Working clock", "Clock · 9 periods*"),
    ("rain", "Wait for rain", "Tank · wait for rain*"),
    ("wind", "Wind", "* wind branches · *"),
    ("chair", "Chair", "Chair repair passed 8/8 pushes after withdrawal and 8/8 stronger pushes*"),
    ("shy", "Shy", "Shy · *"),
    ("playful", "Playful", "Playful · *"),
    ("synchronize", "Synchronize", "Careful · *"),
    ("communicate", "Four flashes", "Communicating · *"),
    ("area", "Live Area", "Area · *"),
    ("engineering", "Inspect design", "Arm residual *"),
    ("teach", "Demonstrate", "Energy control at *"),
    ("karma", "Fit Karma", "Karma hinge gains *"),
    ("imported", "Import example", "Imported * golden vectors*"),
    ("predict", "Forecast", "Eight-step particle forecast over 72 held windows*"),
    ("bell", "Plan bell", "Bell rang 1 times*"),
    ("sequential", "Build in order", "Hillside · *"),
    ("exception", "Allow exceptions", "Hillside · *"),
    ("learn", "Train swing", None),
    ("reinforce", "Reinforce", None),
)


def action(button, expected, label="Laboratory status"):
    return (f'click button "{button}" in "Laboratory"\n'
            f'wait for label "{label}" in "Laboratory" value "{expected}"\n')


def header(name, key, timeout):
    return (f'case {name}\ntags geist\noutput 1920x1200\ntimeout {timeout}\n'
            f'data "experiment-{key}"\n')


def cases(training):
    open_panel = ('wait for button "Geist" in "Laboratory"\n'
                  'click button "Geist" in "Laboratory"\n')
    for key, title, result in STUDIES:
        if result is None:
            result = training[key] + "*"
        name = f"geist_extended_{key}"
        yield name, (header(name, key, 320)
                     + 'place "Laboratory"\n' + open_panel
                     + f'wait for button "{title}" in "Laboratory"\n'
                     + action(title, "Draft *")
                     + action("Run experiment", result)
                     + action("Keep result", "Kept *")
                     + "settle 3\n")

        # A shared data folder retains the saved scene and the Cell. The
        # driver starts a new process for every case, including this one.
        name = f"geist_restarted_{key}"
        checks = (header(name, key, 180) + open_panel
                  + 'wait for button "Reopen result" in "Laboratory"\n'
                  + action("Reopen result", "Reopened *")
                  + action("Replay result", "Replayed offline*")
                  + action("Show evidence", "Evidence *"))
        if key == "visit":
            checks += action("Fork at 3.15 s", "Paused at 3.15 *")
            checks += action("Resume trial", "Fork complete · *")
        if key in ("hillside", "furnished"):
            checks += action("Trace beam", "* · lot *")
        if key == "hillside":
            checks += action("Without T04", "*T04 removed*", "Geist experiment")
            checks += action("Run experiment", "Hillside · *")
        checks += action("Release behavior", "Released · retained results and kept designs remain")
        yield name, checks + "tree\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--training", type=Path, required=True,
                        help="The validated training-labels.json from the same product run")
    parser.add_argument("--host", choices=("null", "headless"), default="null")
    args = parser.parse_args()
    output = args.output.resolve()
    if not output.is_relative_to(Path("target").resolve()) or output.exists():
        raise ValueError("Use a new report file under target/")
    output.parent.mkdir(parents=True, exist_ok=True)
    scratch = runpy.run_path(str(Path(__file__).with_name("geist_product.py")))["scratch"]
    with tempfile.TemporaryDirectory(prefix="gst-", dir="/tmp") as tmp:
        root = Path(tmp)
        files = {}
        training = json.loads(args.training.read_text())
        for name, text in cases(training):
            if name in files:
                raise ValueError(f"Duplicate case {name}")
            files[name] = root / f"{name}.case"
            files[name].write_text(text)
        subprocess.run([args.program.resolve(), "drive", "--patient", "--host", args.host,
                        "--limit", "360", "--report", output, *files.values()],
                       check=True, env=scratch(root), timeout=7200)
    result = json.loads(output.read_text())
    if (result["passed"] != len(files) or result["total"] != len(files)
            or [row["case"] for row in result["cases"]] != list(files)
            or not all(row["passed"] and row["steps_run"] == row["steps_total"]
                       for row in result["cases"])):
        raise AssertionError(f"Incomplete desktop replay. Inspect {output}")


if __name__ == "__main__":
    main()
