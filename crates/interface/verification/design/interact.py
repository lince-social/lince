import json
from math import ceil
from pathlib import Path
import re
import sys

from defaults import added, entries


buttons = {
    "boards_assertions": ("Choose assertion", 'label "No assertions without a target*" shown'),
    "game_kamalie": ("Play Kamalie", 'label "Kamalie status" value "Arrows move*"'),
    "kanban": ("Configure the Todo column*", 'label "Selected item" value "Todo"'),
    "laboratory_clay": ("Brush", 'button "Brush" value "Brush: 12 cm"'),
    "laboratory_domains": ("Thermal", 'label "Thermal mass cooling" shown'),
    "laboratory_garden": ("Step", 'label "Cell garden status" value "*generation 1 *"'),
    "laboratory_motion": ("Play 0.25 s", 'label "Movement clip status" value "*time 0.250 s"'),
    "laboratory_rig": ("Bend 15°", 'label "Rigged arm region" value "Elbow at 15°*"'),
    "laboratory_stone": ("Carve under the stone", 'label "Resting stone support" value "Edit 2:*"'),
    "life_time_castle": ("Memento mori. Clock controls", 'button "Hide clock controls" shown'),
    "media_hand_camera": ("Next camera", 'label "Hand Camera choices" value "Camera 1 *"'),
    "media_preview": ("Test video texture", 'label "Media preview status" value "Synthetic video preview*"'),
    "sands_overview": ("Overview", 'button "Item list" shown'),
    "spaces_drawing": ("Red", 'button "Red" focused'),
    "spaces_map": ("+", 'label "Map controls" value "Zoom 2.0 *"'),
    "spaces_freedoom": ("Licenses and credits", 'button "Doomgeneric" shown'),
    "spaces_visibility": ("Choose Record", 'button "Saved place" shown'),
    "sync_castle": ("Add sync", 'label "Records and folders" shown'),
    "terminal": ("Open shell", 'button "Open shell" focused'),
}

selections = {
    "composition": ('label "A new composition*"', "Composition 1"),
    "sands_square": ('group "Square"', "Square 1"),
    "sands_text": ('group "Square"', "Plain text 1"),
    "sands_image": ('label "Image Sand"', "Image Sand 1"),
}


def probe(case, entry):
    key = case["case"]
    name = key.removeprefix("store_")
    tree = added(case)
    fields = [match[1] for line in tree.splitlines()
              if " disabled " not in line and (match := re.match(r"  field “([^”]+)”", line))]
    if fields:
        target = "field " + json.dumps(fields[0], ensure_ascii=False)
        if tree.count(f"field “{fields[0]}”") > 1:
            target += " #1"
        task = f"""settle 0.55
click {target}
expect {target} focused
key Ctrl+A
type "7"
expect {target} value "7"
tree"""
        size, timeout, patience = (640, 480), 9, 2.5
    elif name == "laboratory_cave":
        task = """wait for label "Cave overhang support" value "Passage open*"
tree
click button "Fill the passage"
wait for label "Cave overhang change" value "Filled the passage*"
expect label "Cave overhang support" value "Passage open*"
tree"""
        size, timeout, patience = (1440, 1024), 60, 25
    else:
        if name == "boards_calendar":
            year = int(re.search(r'button “Choose year” = “(\d+)”', tree)[1])
            action = 'click button "Next year"'
            expected = f'button "Choose year" value "{year + 1}"'
        elif name in buttons:
            button, expected = buttons[name]
            action = "click button " + json.dumps(button, ensure_ascii=False)
        elif name in selections:
            target, selected = selections[name]
            action = 'edit on\nwait for group "Edit panel"\nclick ' + target
            expected = f'label "Selected item" value "{selected}"'
        else:
            raise ValueError(f"Choose a deliberate interaction for {key}")
        task = f"settle 0.65\ntree\n{action}\nsettle 0.7\nexpect {expected}\ntree"
        size, timeout, patience = (1440, 1024), 10, 3
    width, height = [max(minimum, ceil(x + 96)) for minimum, x in zip(size, entry["size"])]
    return f"""case {key}
output {width}x{height}
timeout {timeout}
patience {patience}
provider scripted
place {json.dumps(entry['kind'])}
{task}
"""


def generate(folder, destination):
    registry = entries(json.loads((folder / "results.json").read_text()))
    cases = json.loads((folder / "defaults/results.json").read_text())["cases"]
    if len(cases) != len(registry) or {case["case"] for case in cases} != registry.keys():
        raise ValueError("Run the complete gallery first")
    if any(case.get("passed") is not True or not added(case) for case in cases):
        raise ValueError("A Store placement did not produce a complete control tree")
    scripts = {case["case"]: probe(case, registry[case["case"]]) for case in cases}
    destination.mkdir(parents=True, exist_ok=False)
    for key, text in scripts.items():
        (destination / f"{key}.case").write_text(text)
    print(f"Generated {len(scripts)} Store probes")


if __name__ == "__main__":
    generate(Path(sys.argv[1]), Path(sys.argv[2]))
