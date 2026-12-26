import json
import re
import sys
from html import escape
from math import ceil
from pathlib import Path


def entries(report):
    detail = next(
        (step.get("detail", {})
         for case in report["cases"] if case["case"] == "store_components_show"
         for step in case["steps"] if step["step"] == "components"),
        {},
    )
    shown = detail.get("shown", detail.get("registry", []))
    if not shown:
        raise ValueError("The desktop report is missing the Store registry")
    labels = {"store_" + re.sub("[^a-zA-Z0-9]", "_", item["kind"]): item for item in shown}
    if len(shown) != len(labels):
        raise ValueError("Store entries must have distinct case names")
    return labels


def generate(folder, labels):
    folder.mkdir(parents=True, exist_ok=True)
    for key, item in labels.items():
        width, height = (ceil(x) + 96 for x in item["size"])
        (folder / f"{key}.case").write_text(
            f"case {key}\n"
            f"output {max(640, width)}x{max(480, height)}\n"
            "timeout 20\nprovider scripted\n"
            "tree\n"
            f"place {json.dumps(item['kind'])}\n"
            "settle 1.5\ntree\nsnapshot \"default\"\n"
        )


def added(case):
    trees = []
    for step in case.get("steps", []):
        if step["step"] == "tree":
            blocks = re.split(r"(?m)(?=^item \d+ )", step["detail"]["tree"])
            trees.append({b.split()[1]: b for b in blocks if b.strip()})
    if len(trees) != 2:
        return ""
    before, after = trees
    return "".join(block for key, block in after.items() if key not in before)


def bounds(tree):
    measured = 0
    outside = []
    size = None
    for line in tree.splitlines():
        if line.startswith("item "):
            dimensions = re.search(r" ([\d.]+)x([\d.]+)$", line)
            size = tuple(map(float, dimensions.groups())) if dimensions else None
            continue
        rect = re.search(r" \[([-\d.]+) ([-\d.]+) ([\d.]+) ([\d.]+)\] slot 0$", line)
        if not size or not rect:
            continue
        x, y, width, height = map(float, rect.groups())
        if not width or not height:
            continue
        measured += 1
        if x < -2 or y < -2 or x + width > size[0] + 2 or y + height > size[1] + 2:
            outside.append(line.strip())
    return measured, outside


def targets(tree):
    measured = 0
    small = []
    overlaps = []
    slots = {}
    for line in tree.splitlines():
        if line.startswith("item "):
            slots.clear()
            continue
        if not line.lstrip().startswith(("button ", "field ", "combo ", "check ", "slider ", "link ")):
            continue
        rect = re.search(r" \[([-\d.]+) ([-\d.]+) ([\d.]+) ([\d.]+)\] slot (\d+)$", line)
        if not rect:
            continue
        x, y, width, height = map(float, rect.groups()[:4])
        if not width or not height:
            continue
        measured += 1
        label = line.strip()
        if min(width, height) < 24:
            small.append(label)
        peers = slots.setdefault(rect[5], [])
        right, bottom = x + width, y + height
        for left, top, r, b, peer in peers:
            if min(right, r) - max(x, left) > 2 and min(bottom, b) - max(y, top) > 2:
                overlaps.append(f"{peer}\n{label}")
        peers.append((x, y, right, bottom, label))
    return measured, small, overlaps


def gallery(folder, labels, report):
    cases = {case["case"]: case for case in report["cases"]}
    cards = []
    missing = []
    total = 0
    flagged = 0
    measured_targets = 0
    undersized = 0
    overlapping = 0
    for key, item in labels.items():
        case = cases.get(key, {})
        path = f"frames/{key}/default.png"
        controls = added(case)
        if case.get("passed") and (folder / path).is_file() and controls:
            view = f'<a href="{path}"><img loading="lazy" alt="Open {escape(item["name"])} at full size" src="{path}"></a>'
        else:
            missing.append(key)
            view = '<strong>Missing frame or placement</strong>'
        measured, outside = bounds(controls)
        total += measured
        flagged += len(outside)
        count, small, overlaps = targets(controls)
        measured_targets += count
        undersized += len(small)
        overlapping += len(overlaps)
        warning = ""
        for heading, rows in [("Check bounds", outside), ("Small targets", small), ("Possible overlap", overlaps)]:
            if rows:
                warning += f'<details open><summary>{heading}</summary><pre>{escape(chr(10).join(rows))}</pre></details>'
        size = " × ".join(f"{x:g}" for x in item["size"])
        tree_text = escape(controls or "No new item in the sampled control tree")
        cards.append(f"""<article>
{view}
<h2>{escape(item["name"])}</h2>
<small>{escape(item["kind"])} · {size}</small>
<p>{escape(item["task"])}</p>
{warning}
<details><summary>New items and controls</summary><pre>{tree_text}</pre></details>
</article>""")
    (folder / "index.html").write_text(f"""<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Lince · Store review</title>
<style>
body {{font:16px/1.5 system-ui; color:#192034; background:#f4f5f8; margin:4vw}}
main {{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,380px),1fr));gap:20px;align-items:start}}
article {{background:white;padding:18px;border:1px solid #d6dae1;min-width:0}}
img {{width:100%;height:300px;object-fit:contain;background:#121214}}
h2 {{margin:12px 0 0;font-size:19px}} small {{color:#515b72}}
summary {{cursor:pointer;color:#3844a6}} pre {{overflow:auto;max-height:22rem}}
form:not([hidden]) {{display:flex;align-items:center;flex-wrap:wrap;gap:12px;margin:22px 0}}
input {{font:inherit;padding:6px 10px;min-width:0;flex:1;max-width:32rem}}
:focus-visible {{outline:3px solid #4b4acf;outline-offset:3px}}
</style>
<h1>Lince · Store review</h1>
<p>{len(labels)-len(missing)} of {len(labels)} captures · Default size · Scripted provider</p>
<p>Open a frame for the original image. The control tree can include offscreen rows. See the <a href="../inventory.md">inventory</a> for separate interaction cases.</p>
<p>{flagged} of {total} measured controls extend beyond their item by over 2 pixels. This check excludes scroll content and nested coordinate systems.</p>
<p>{undersized} of {measured_targets} measured targets are smaller than 24 × 24. {overlapping} pairs overlap by more than 2 pixels on both axes. Only targets within the same item and coordinate system are compared.</p>
<form role="search" hidden>
<label for="query">Find a component, task or control</label>
<input id="query" type="search" autocomplete="off">
<output for="query" aria-live="polite"></output>
</form>
<main>{''.join(cards)}</main>
<script>
const form = document.querySelector('form')
const search = document.querySelector('input')
const count = document.querySelector('output')
const entries = Array.from(document.querySelectorAll('article'), card => [card, card.textContent.toLowerCase()])
function filter() {{
  const text = search.value.trim().toLowerCase()
  let shown = 0
  for (const [card, content] of entries) {{
    card.hidden = !content.includes(text)
    if (!card.hidden) shown++
  }}
  count.textContent = shown + ' of ' + entries.length + ' components'
}}
form.hidden = false
form.addEventListener('submit', event => event.preventDefault())
search.addEventListener('input', filter)
filter()
</script></html>""")
    if missing:
        raise SystemExit(f"Missing Store frames or placements for {', '.join(missing)}")


if __name__ == "__main__":
    mode, root = sys.argv[1:]
    folder = Path(root)
    labels = entries(json.loads((folder / "results.json").read_text()))
    if mode == "generate":
        generate(folder / "defaults/cases", labels)
    elif mode == "gallery":
        gallery(folder / "defaults", labels, json.loads((folder / "defaults/results.json").read_text()))
    else:
        raise SystemExit("Expected generate or gallery")
