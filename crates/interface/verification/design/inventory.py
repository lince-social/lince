import json
import re
import sys
from pathlib import Path


crates = Path(__file__).resolve().parents[3]
interface = crates / "interface"
organ = crates / "sync/src/organ"


def lines(directory, key):
    needle = f'"{key}"'
    for path in sorted(directory.glob("*.rs")):
        if path.name in {"forms.rs", "tests.rs"}:
            continue
        code = path.read_text().split("#[cfg(test)]")[0]
        for index, line in enumerate(code.splitlines(), start=1):
            if needle in line:
                yield f"{path.name}:{index}"


def social_commands():
    source = (crates / "nucleus/src/social.rs").read_text()
    variants = source.split("pub enum Command {", 1)[1].split("\n}", 1)[0]
    for name in re.findall(r"^    ([A-Z]\w+)\b", variants, re.MULTILINE):
        yield re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()


def organ_commands():
    source = (interface / "src/adapter/sync/organ.rs").read_text()
    groups = source.split("const GROUPS:", 1)[1].split("\n];", 1)[0]
    yield from re.findall(r'"([a-z][a-z-]+)"', groups)
    yield "register-organ"


def references():
    missing = []
    print("## Organ source references\n")
    print("A match identifies a candidate handler. A replay or a live check must still establish reachability, authority and effect.\n")
    print("| Family | Command | Candidate handlers in `crates/sync/src/organ` |")
    print("|---|---|---|")
    for family, names in [("Organ", organ_commands()), ("Social", social_commands())]:
        for key in sorted(set(names)):
            if key == "import-profile-image-data":
                handlers = "Internal byte input excluded by the adapter. The file picker uses import-profile-image."
            else:
                handlers = ", ".join(lines(organ, key))
                if not handlers:
                    missing.append(key)
            print(f"| {family} | `{key}` | {handlers or 'Open'} |")
    return missing


def catalogue(report):
    components = next(
        (step["detail"]["shown"]
         for case in report["cases"] if case["case"] == "store_components_show" and case["passed"]
         for step in case["steps"] if step["step"] == "components"),
        [],
    )
    placed = {}
    for case in report["cases"]:
        for step in case.get("steps", []):
            match = re.fullmatch(r'place "([^"]+)"', step["step"])
            if match:
                placed.setdefault(match[1], set()).add(case["case"] + ("" if case["passed"] else " (failed)"))
    print(f"\n## Store placement across {len(components)} registered entries\n")
    print("Each entry uses the registered size and description. Live controls include labels. A placement without a dedicated case leaves the workflow open.\n")
    print("| Component | Kind | Size | Registered task | Live controls | Cases placing this entry |")
    print("|---|---|---|---|---:|---|")
    for entry in components:
        name = entry["name"]
        size = " × ".join(f"{x:g}" for x in entry["size"])
        cases = ", ".join(sorted(placed.get(name, [])))
        task = entry["task"].replace("|", r"\|").replace("\n", " ")
        print(f"| {name} | `{entry['kind']}` | {size} | {task} | {entry['controls']} | {cases or 'Open'} |")
    if not components:
        raise SystemExit("Missing a successful store_components_show case")


if __name__ == "__main__":
    print("# Design inventory\n")
    gaps = references()
    if len(sys.argv) > 1:
        catalogue(json.loads(Path(sys.argv[1]).read_text()))
    if gaps:
        raise SystemExit(f"Review missing source references for {', '.join(gaps)}")
