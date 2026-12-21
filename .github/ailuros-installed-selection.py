"""Read installed reports independently of the driver's suite selection."""
import hashlib
import json
import re
import sys
from pathlib import Path

MANDATORY = "protein_area_filter_visible_and_selectable"


def require(value, message):
    if not value:
        raise ValueError(message)


def catalog():
    """The full checked-in recipes are the expected inputs, even if omitted at link time."""
    recipes = {}
    for path in Path("crates/interface/cases").glob("*.case"):
        content = path.read_bytes()
        source = content.decode("utf-8")
        tags = set()
        for row in re.findall(r"^tags (.*)$", source, re.M):
            tags.update(row.split())
        if tags.isdisjoint(("interface", "ailuros", "ailuros-journey")):
            continue
        names = re.findall(r"^case (\S+)", source, re.M)
        require(len(names) == 1 and names[0] not in recipes, f"{path}: ambiguous case name")
        recipes[names[0]] = (tags, hashlib.sha256(content).hexdigest())
    return recipes


def validate(result, file, suite, revision, recipes):
    require(result["host"] == "null" and result["suite"] == suite, f"{file}: wrong selection")
    require(result["stopped"] is False and result["failed"] == 0, f"{file}: incomplete")
    names = [case["case"] for case in result["cases"]]
    require(names and names[0] == MANDATORY, f"{file}: Protein must run first")
    fast = {name for name, (tags, _) in recipes.items() if "ailuros" in tags}
    interface = {name for name, (tags, _) in recipes.items() if "interface" in tags}
    journeys = {name for name, (tags, _) in recipes.items() if "ailuros-journey" in tags}
    require(MANDATORY in interface and fast and journeys and fast <= interface
            and interface.isdisjoint(journeys), f"{file}: invalid tag partition")
    expected = interface if suite == "all" else fast | journeys | {MANDATORY}
    require(set(names) == expected, f"{file}: differing cases {sorted(set(names) ^ expected)}")
    require(len(expected) == len(names) == result["total"] == result["passed"],
            f"{file}: duplicate case or missing pass")
    if suite == "ailuros":
        require(set(names[-len(journeys):]) == journeys, f"{file}: journeys must follow fast cases")
    for index, (case, replay) in enumerate(zip(result["cases"], result["reproduce"], strict=True)):
        name = case["case"]
        require(case["passed"] and case["failed_steps"] == 0
                and case["steps_run"] == case["steps_total"] > 0, f"{file}: {name} missing steps")
        require(replay["order"] == index and replay["passed"] and replay["first_divergence"] is None,
                f"{file}: {name} replay did not match")
        require(replay["build"]["optimized"] and replay["build"]["revision"] == revision,
                f"{file}: {name} from another build")
        require(replay["recipe"] == {"case": name, "sha256": recipes[name][1]},
                f"{file}: {name} recipe changed")
    return names


def self_test():
    """A successful exit alone must not qualify a shortened or substituted run."""
    from copy import deepcopy

    tags = {MANDATORY: ({"interface"}, "a"), "edit": ({"interface", "ailuros"}, "b"),
            "save": ({"ailuros-journey"}, "c")}

    def example(suite, names):
        cases = [dict(case=name, passed=True, failed_steps=0, steps_run=1, steps_total=1)
                 for name in names]
        played = [dict(order=i, recipe=dict(case=name, sha256=tags[name][1]),
                       build=dict(revision="this", optimized=True), passed=True, first_divergence=None)
                  for i, name in enumerate(names)]
        return dict(host="null", suite=suite, stopped=False, failed=0, total=len(names),
                    passed=len(names), cases=cases, reproduce=played)

    def refuse(data):
        try:
            validate(data, "fixture", data["suite"], "this", tags)
        except ValueError:
            return
        raise AssertionError("accepted a broken selection")

    for suite, names in [("all", [MANDATORY, "edit"]), ("ailuros", [MANDATORY, "edit", "save"])]:
        original = example(suite, names)
        require(validate(original, "fixture", suite, "this", tags) == names, "valid selection")
        refuse(example(suite, names[:-1]))
        refuse(example(suite, names + names[-1:]))
        refuse(example(suite, names[::-1]))
        for key, field, value in [("recipe", "sha256", "replaced"), ("build", "revision", "old")]:
            changed = deepcopy(original)
            changed["reproduce"][0][key][field] = value
            refuse(changed)
        original["cases"][0]["steps_run"] = 0
        refuse(original)
    refuse(example("ailuros", [MANDATORY, "save", "edit"]))
    refuse(example("all", [MANDATORY, "edit", "save"]))


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        raise SystemExit(0)
    mode, folder, revision = sys.argv[1:]
    root = Path(folder)
    expected = catalog()
    suites = {}
    for suite in ("all", "ailuros"):
        file = root / f"installed-{mode}-{suite}-report.json"
        suites[suite] = validate(json.loads(file.read_bytes()), file, suite, revision, expected)
    proof = {"revision": revision, "mode": mode, "cases": suites, "passed": True}
    (root / f"installed-{mode}-selection.json").write_text(json.dumps(proof, indent=2) + "\n")
    print(f"{mode}: verified {len(suites['all'])} interface and {len(suites['ailuros'])} Ailuros cases")
