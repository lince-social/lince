from collections import Counter
from functools import cache
import json
import re
import sys
from pathlib import Path

from defaults import targets


crates = Path(__file__).resolve().parents[3]


@cache
def source(path):
    return (crates / path).read_text()


def variants(path, name):
    body = source(path).split(f"pub enum {name} {{", 1)[1].split("\n}", 1)[0]
    keys = re.findall(r"^    ([A-Z]\w+)\b", body, re.MULTILINE)
    if not keys:
        raise ValueError(f"No {name} variants in {path}")
    return keys


def sources(*patterns):
    return tuple(sorted({
        path.relative_to(crates)
        for pattern in patterns for path in crates.glob(pattern)
        if not any(part == "tests" or part.endswith("_tests.rs") for part in path.parts)
        and path.name != "tests.rs"
    }))


def production_lines(path):
    lines = source(path).splitlines()
    testing = False
    for number, line in enumerate(lines, 1):
        if line.startswith("#[cfg(test)]"):
            testing = True
        if not testing:
            yield number, line
        if testing and (line == "}" or line.startswith("mod ") and line.endswith(";")):
            testing = False


def matches(paths, needle):
    pattern = re.compile(needle)
    for path in paths:
        for i, line in production_lines(path):
            if pattern.search(line):
                yield f"{path}:{i}"
                break


def social_commands():
    for name in variants("nucleus/src/social.rs", "Command"):
        yield re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()


def organ_commands():
    groups = source("interface/src/adapter/sync/organ.rs").split("const GROUPS:", 1)[1].split("\n];", 1)[0]
    yield from re.findall(r'"([a-z][a-z-]+)"', groups)
    yield "register-organ"


def references():
    missing = []
    print("## Organ source references\n")
    print("A match identifies a candidate handler. A replay or a live check must still establish reachability, authority and effect.\n")
    print("| Family | Command | Candidate handlers under `crates` |")
    handlers_in = [p for p in sources("sync/src/organ/*.rs") if p.name != "forms.rs"]
    print("|---|---|---|")
    for family, names in [("Organ", organ_commands()), ("Social", social_commands())]:
        for key in sorted(set(names)):
            if key == "import-profile-image-data":
                handlers = "Internal byte input excluded by the adapter. The file picker uses import-profile-image."
            else:
                handlers = ", ".join(matches(handlers_in, f'"{re.escape(key)}"'))
                if not handlers:
                    missing.append(key)
            print(f"| {family} | `{key}` | {handlers or 'Open'} |")
    return missing


def command_references():
    indirect = {
        ("organ", "Qr"): ("sync/src/organ/pages.rs", "qr::pixels", "Local render of the same invitation"),
        ("transfer", "Compose"): ("sync/src/transfer.rs", "model::composer", "Local preset composer"),
        ("actions", "Do"): ("life/src/**/*.rs", "LifeAction::change", "Typed wrapper for the action"),
    }
    families = [
        ("Record", "records/src/actions.rs", "RecordAction", ["records/src/*.rs"]),
        ("Record query", "records/src/runs.rs", "RecordsRun", ["records/src/*.rs"]),
        ("Life", "life/src/actions.rs", "LifeAction", ["life/src/**/*.rs"]),
        ("Life query", "life/src/runs.rs", "LifeRun", ["life/src/**/*.rs"]),
        ("Configuration", "spaces/src/configuration/model.rs", "Request", ["spaces/src/configuration.rs"]),
    ]
    extra = {
        "directory": ["sync/src/castle/*.rs"],
        "transfer": ["sync/src/transfer_policy.rs"],
        "workspace": ["sync/src/remote.rs", "sync/src/organ/identity.rs", "interface/src/store.rs",
                      "interface/src/canvas_host/kanban/remote.rs"],
    }
    for name in ("organ", "directory", "workspace", "blobs", "offers", "location", "plugins", "transfer"):
        path = f"sync/src/{name}.rs"
        families.append((name.capitalize(), path, "Command", [path, f"sync/src/{name}/*.rs", *extra.get(name, [])]))
    print("\n## Native requests\n")
    print("One candidate per file. A direct reference can also be a handler or a pattern match. Verify the actual trigger before accepting the route.\n")
    print("| Family | Variant | Candidate or local route under `crates` |")
    print("|---|---|---|")
    missing = []
    for family, path, enum, patterns in families:
        paths = [p for p in sources(*patterns) if str(p) != path or enum == "Command"]
        for key in variants(path, enum):
            route = indirect.get((Path(path).stem, key))
            if route:
                pattern, call, label = route
                locations = list(matches(sources(pattern), re.escape(call)))
                where = f"{label} · {', '.join(locations[:2])}" if locations else ""
            else:
                where = ", ".join(matches(paths, rf"\b{enum}::{key}\b"))
            if not where:
                missing.append(f"{family}.{key}")
            print(f"| {family} | `{key}` | {where or 'Open'} |")
    return missing


def files_references():
    missing = []
    print("\n## Command Castle requests\n")
    print("A reference in both columns identifies a route for review. Check the selected Record, submitted values and run identity in the replay.\n")
    print("| Request | Castle | Desktop |")
    print("|---|---|---|")
    for key in variants("files/src/runs.rs", "FilesRun"):
        if not key.startswith("Command"):
            continue
        marker = rf"\bFilesRun::{key}\b"
        castle = ", ".join(matches(["files/src/command.rs"], marker))
        adapter = r"commands\.history\(" if key == "CommandHistory" else marker
        desktop = ", ".join(matches(["interface/src/adapter/files.rs"], adapter))
        if not castle or not desktop:
            missing.append(f"FilesRun.{key}")
        print(f"| `{key}` | {castle or 'Open'} | {desktop or 'Open'} |")
    return missing


def transfer_references():
    allowed = source("interface/src/adapter/sync/transfers.rs").split("let allowed = matches!(", 1)[1].split(") ||", 1)[0]
    actions = sorted(set(re.findall(r'"([a-z-]+)"', allowed)))
    if not actions:
        raise ValueError("Missing Transfer action allowlist")
    local = sources("sync/src/transfer.rs", "sync/src/transfer/*.rs", "presentation-models/src/transfers/**/*.rs")
    projection = sources("protein/src/transfers/**/*.rs")
    print(f"\n## Transfer actions across {len(actions)} allowlisted keys\n")
    print("Protein supplies some action payloads conditionally. Verify the matching form, viewer and capability in Transfer details. Identity and supplier matching have separate request checks.\n")
    print("| Action | Form or detail reference | Projection source |")
    print("|---|---|---|")
    receivers = {
        "apply-transfer-cancellation": '"apply_cancellation"',
        "begin-transfer-settlement": '"begin"',
        "compensate-transfer-application": '"compensate" =>',
        "configure-transfer-delivery": '"configure_recipient" =>',
        "create-reversing-transfer-draft": '"create_reversing_transfer"',
        "create-transfer-remainder-draft": '"create_remainder_draft"',
        "designate-transfer-executor": '"designate_executor" =>',
        "propose-transfer-cancellation": '"propose_cancellation"',
        "set-record-stock-limit": '"set_stock_limit" =>',
        "set-transfer-child-requirement": '"set_requirement"',
        "set-transfer-delivery-mode": '"set_mode" =>',
    }
    missing = []
    for key in actions:
        candidate = ", ".join(matches(local, f'"{key}"'))
        projected = ", ".join(matches(projection, f'"{key}"'))
        if not candidate and projected:
            receiver = receivers.get(key)
            if not receiver and key in {
                "enqueue-transfer-delivery", "refresh-transfer-delivery",
                "retry-transfer-delivery", "revoke-transfer-delivery",
            }:
                receiver = "fn delivery("
            if receiver:
                locations = list(matches(sources("sync/src/transfer/detail.rs"), re.escape(receiver)))
                if locations:
                    candidate = f"Projected action · {locations[0]}"
        if not candidate:
            missing.append(key)
        print(f"| `{key}` | {candidate or 'Open'} | {projected or '—'} |")
    return missing


def fiote_references():
    definitions = source("fiote/src/communication/requests.rs")
    known = set()
    for family, variants_block in re.findall(r"variants!\((\w+) \{(.*?)\}\)", definitions, re.S):
        prefix = "connections" if family == "Connection" else family.lower()
        known.update(f"{prefix}.{name}" for name in re.findall(r'"([\w-]+)"\s*=>', variants_block))
    ledger = source("fiote/tests/castle_ledger.rs").split("const LEDGER:", 1)[1].split("\n];", 1)[0]
    entries = re.findall(r'"(\w+\.[\w-]+)",\s*(Control|Named|Run|Nothing)\(', ledger)
    counts = Counter(key for key, _ in entries)
    if not known or not entries:
        raise ValueError("Missing Fiote requests or ledger")
    print(f"\n## Fiote ledger across {len(known)} request keys\n")
    print("See `crates/fiote/tests/castle_ledger.rs` for the exact destinations and reasons. This comparison checks keys only. The native ledger tests check labels.\n")
    print("| Family | Control | Named | Run | Nothing |")
    print("|---|---:|---:|---:|---:|")
    for family in sorted({key.split('.')[0] for key in known}):
        kinds = Counter(home for key, home in entries if key.startswith(family + "."))
        print(f"| {family} | {kinds['Control']} | {kinds['Named']} | {kinds['Run']} | {kinds['Nothing']} |")
    return sorted((known ^ set(counts)) | {k for k, n in counts.items() if n > 1})


def task_groups():
    return {
        "Everyday Castles and Sands": {
            "Organ": "organ-overview organ-pages organ-pt contact-setting limit-363 limit-364 width-big",
            "Sync": "sync_setup sync_portuguese",
            "Command": "lingua_command lingua_command_reopen command_terminal command_recovery",
            "Transfer": "transfer_search_survives_refresh transfer_reopen",
            "Karma": "design_gallery karma_review karma_reopen",
            "Record": "record-direct record-esc record_identity record_identity_reopen",
            "Simple Sands": "sand_controls sand_controls_reopen",
            "Fiote": "fiote_frame fiote_drafts fiote_back fiote_settings fiote_retry fiote_cross_account fiote_cross_account_reopen fiote_organ fiote_organ_reopen fiote_workspace fiote_workspace_reopen",
            "Edit": "edit_panel_usable_bounds edit_panel_usable_bounds_narrow design-one-workspace design-notes-overlap design-organ-and-notes design-fiote-access",
            "Areas and Custom Castles": "design_save_selection design_local_copy design_local_reopen design_operation_completion design_area_isolation design-local-and-broadcast design-area-isolation design-save-pinned design-save-unpinned design-saved-group",
            "Kanban": "kanban_move kanban_refused kanban_reopen",
            "Protein": "protein_area_filter_visible_and_selectable protein_preview_spawn_update_remove",
            "Todo": "queue-english queue-pt",
        },
        "Models built from data": {
            "Mechanism": "mechanism_authoring mechanism_reopen mechanism_many mechanism_many_reopen mechanism_selection mechanism_pause chain_change chain_change_reopen",
            "Assembly": "ailuros_assembly",
            "Component behavior": "ailuros_component_behavior ailuros_component_behavior_reopen",
            "Electrical sheet and board": "ailuros_commodity_sheet ailuros_protoboard ailuros_simulation_detail ailuros_simulation_detail_reopen",
        },
        "Specialist benches and studies": {
            "Bench controls": "design_benches mechanism_presets pipe",
            "Lamp comparison": "design_lamp_edits design_lamp_readback",
            "Heat": "design_heat_report",
        },
    }


def journeys(report):
    results = {case["case"]: case["passed"] for case in report["cases"]}
    print("\n## Evidence by task\n")
    print("Each row requires every named replay to pass in this run. These totals measure the listed scripts only. Live providers, physical devices, unaided use and a full feature review need separate evidence.\n")
    for section, tasks in task_groups().items():
        rows = []
        complete = 0
        for task, names in tasks.items():
            cases = names.split()
            failed = [key for key in cases if results.get(key) is False]
            absent = [key for key in cases if key not in results]
            passed = len(cases) - len(failed) - len(absent)
            complete += passed == len(cases)
            rows.append(f"| {task} | {passed}/{len(cases)} | {', '.join(failed) or '—'} | {', '.join(absent) or '—'} |")
        print(f"### {section} · {complete}/{len(tasks)} rows passed\n")
        print("| Task | Passed | Failed | Missing |")
        print("|---|---:|---|---|")
        print(*rows, sep="\n", end="\n\n")


def catalogue(report):
    components = next(
        (step["detail"]["shown"]
         for case in report["cases"] if case["case"] == "store_components_show" and case["passed"]
         for step in case["steps"] if step["step"] == "components"),
        [],
    )
    examples = {}
    for path in sources("interface/cases/*.case", "interface/verification/**/*.case"):
        for name in re.findall(r'^place "([^"]+)"', source(path), re.MULTILINE):
            examples.setdefault(name, set()).add(path.name)
    placed = {}
    for case in report["cases"]:
        for step in case.get("steps", []):
            match = re.fullmatch(r'place "([^"]+)"', step["step"])
            if match:
                placed.setdefault(match[1], set()).add(case["case"] + ("" if case["passed"] else " (failed)"))
    print(f"\n## Store placement across {len(components)} registered entries\n")
    print("Each entry uses the registered size and description. Live controls include labels. Existing scripts are leads for review. Only the run column reports actual execution.\n")
    names = {entry["name"] for entry in components}
    print(f"\nExplicit placements in this run cover {len(names & placed.keys())} of {len(names)} names. Local case files mention {len(names & examples.keys())} of them.\n")
    print("| Component | Kind | Size | Registered task | Live controls | Cases placing this entry in this run | Example case on disk |")
    print("|---|---|---|---|---:|---|---|")
    for entry in components:
        name = entry["name"]
        size = " × ".join(f"{x:g}" for x in entry["size"])
        cases = ", ".join(sorted(placed.get(name, [])))
        task = entry["task"].replace("|", r"\|").replace("\n", " ")
        example = min(examples.get(name, []), default="Open")
        print(f"| {name} | `{entry['kind']}` | {size} | {task} | {entry['controls']} | {cases or 'Open'} | {example} |")
    if not components:
        raise SystemExit("Missing a successful store_components_show case")


def replay_targets(report):
    count = samples = small = overlaps = 0
    flagged = []
    for case in report["cases"]:
        for index, step in enumerate(case["steps"], 1):
            if step["step"] != "tree":
                continue
            tree = step.get("detail", {}).get("tree")
            if not tree:
                continue
            samples += 1
            measured, tiny, pairs = targets(tree)
            count += measured
            small += len(tiny)
            overlaps += len(pairs)
            if tiny or pairs:
                flagged.append((case["case"], index, len(tiny), len(pairs)))
    print(f"\n## Interactive targets across {samples} control trees\n")
    print(f"Of {count} target observations, {small} are smaller than 24 × 24. "
          f"{overlaps} pairs overlap by more than 2 pixels on both axes within the same item and slot. "
          "The same control can appear in multiple steps. Only explicit tree samples are included.")
    if flagged:
        print("\nFind these steps in `results.json` to inspect each target and its coordinates.\n")
        print("| Case | Step | Small targets | Overlapping pairs |")
        print("|---|---:|---:|---:|")
        for name, index, tiny, pairs in flagged:
            print(f"| `{name}` | {index} | {tiny} | {pairs} |")


if __name__ == "__main__":
    print("# Design inventory\n")
    gaps = references() + command_references() + files_references() + transfer_references() + fiote_references()
    if len(sys.argv) > 1:
        report = json.loads(Path(sys.argv[1]).read_text())
        journeys(report)
        replay_targets(report)
        catalogue(report)
    if gaps:
        raise SystemExit(f"Review missing source references for {', '.join(gaps)}")
