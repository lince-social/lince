import json
import re
import sys
from html import escape
from math import ceil
from pathlib import Path


def entries(report):
    shown = next(
        step["detail"]["shown"]
        for case in report["cases"] if case["case"] == "store_components_show" and case["passed"]
        for step in case["steps"] if step["step"] == "components"
    )
    labels = {"store_" + re.sub("[^a-zA-Z0-9]", "_", item["kind"]): item for item in shown}
    if not shown or len(shown) != len(labels):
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


def gallery(folder, labels, report):
    cases = {case["case"]: case for case in report["cases"]}
    cards = []
    missing = []
    for key, item in labels.items():
        case = cases.get(key, {})
        path = f"frames/{key}/default.png"
        controls = added(case)
        if case.get("passed") and (folder / path).is_file():
            view = f'<a href="{path}"><img loading="lazy" alt="Open {escape(item["name"])} at full size" src="{path}"></a>'
        else:
            missing.append(key)
            view = '<strong>Missing capture</strong>'
        size = " × ".join(f"{x:g}" for x in item["size"])
        tree_text = escape(controls or "No new item in the sampled control tree")
        cards.append(f"""<article>
{view}
<h2>{escape(item["name"])}</h2>
<small>{escape(item["kind"])} · {size}</small>
<p>{escape(item["task"])}</p>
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
</style>
<h1>Lince · Store review</h1>
<p>{len(labels)-len(missing)} of {len(labels)} captures · Default size · Scripted provider</p>
<p>Open a frame for the original image. The control tree can include offscreen rows. See the <a href="../inventory.md">inventory</a> for separate interaction cases.</p>
<main>{''.join(cards)}</main></html>""")
    if missing:
        raise SystemExit(f"Missing Store frames for {', '.join(missing)}")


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
