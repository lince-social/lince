from html import escape
import json
from pathlib import Path
import re
import sys
from urllib.parse import quote

from inventory import task_groups


PAGE = """<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Lince · Interface review</title>
<style>
*{box-sizing:border-box}
body{font:16px/1.5 system-ui,sans-serif;color:#18171f;background:#f6f6f9;margin:0}
main{max-width:1440px;padding:clamp(16px,4vw,64px);margin:auto}
h1{font-size:clamp(2em,5vw,4.2em);line-height:1.1;letter-spacing:-.045em;margin:.25em 0}
h2{margin:2em 0 .45em;letter-spacing:-.025em;font-size:1.5rem}
h3{font-size:1.05rem;margin:.45em 0 0}
a{color:#3730a3;text-underline-offset:4px}
nav,form{display:flex;align-items:center;gap:16px;flex-wrap:wrap;margin:22px 0}
input{font:inherit;accent-color:#3730a3}
input[type=search]{width:min(100%,38rem);border:1px solid #9997b6;padding:10px 13px}
:focus-visible{outline:3px solid #6366f1;outline-offset:3px}
p{max-width:78ch}small{font-weight:650;color:#51536a}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,312px),1fr));gap:14px}
article,aside{background:#fff;border:1px solid #dedee7;padding:16px;min-width:0;overflow-wrap:anywhere}
aside b{display:block;font-size:1.7em;color:#3730a3;letter-spacing:-.04em}
img{display:block;background:#151518;width:100%;height:210px;object-fit:contain;margin-bottom:.8em}
summary{cursor:pointer;margin:.7em 0 0;color:#3730a3}
details a{display:block;margin:.4em 0}
[data-open] small{color:#9a3412}
[data-open]{border-left:4px solid #bf5419}
[hidden]{display:none}
</style>
<main>
"""

FILTER = """<form onsubmit="return false">
<input type="search" id="q" aria-label="Filter by task or frame" placeholder="Find a component, task or frame">
<label><input type="checkbox" id="open"> Failed or missing</label>
<output id="count" aria-live="polite"></output></form>"""

SCRIPT = """</main>
<script>
const input = document.querySelector('#q');
const problems = document.querySelector('#open');
function filter() {
    const words = input.value.toLowerCase().trim().split(/\\s+/);
    let visible = 0;
    for (const group of document.querySelectorAll('section')) {
        const before = visible;
        for (const card of group.querySelectorAll('article')) {
            const content = (card.textContent + ' ' + card.dataset.key).toLowerCase();
            card.hidden = (problems.checked && !card.hasAttribute('data-open')) ||
                !words.every(word => content.includes(word));
            if (!card.hidden) visible++;
        }
        group.hidden = before === visible;
    }
    document.querySelector('#count').textContent = visible + ' cases shown';
}
input.addEventListener('input', filter);
problems.addEventListener('change', filter);
filter();
</script></html>"""


def card(folder, name, task, case):
    status = "Missing" if case is None else "Passed" if case["passed"] else "Failed"
    marker = "" if status == "Passed" else " data-open"
    parts = [f'<article data-key="{escape(name)}"{marker}>']
    pictures = []
    if case and re.fullmatch(r"[\w-]+", name):
        pictures = sorted((folder / "frames" / name).glob("*.png"))
    if pictures:
        first = quote(pictures[0].relative_to(folder).as_posix())
        parts.append(f'<a href="{first}"><img loading="lazy" alt="{escape(task)} · {escape(pictures[0].stem)}" src="{first}"></a>')
    title = name.replace("_", " ").replace("-", " ").capitalize()
    parts.append(f'<small>{status} · {escape(task)}</small><h3>{escape(title)}</h3>')
    if status == "Failed":
        failure = case.get("failure") or {}
        parts.append(f'<p>{escape(failure.get("reason") or "See the driver report.")}</p>')
    if pictures:
        parts.append(f'<details><summary>All frames ({len(pictures)})</summary>')
        for picture in pictures:
            url = quote(picture.relative_to(folder).as_posix())
            label = escape(picture.stem.replace("-", " "))
            parts.append(f'<a href="{url}">{label}</a>')
        parts.append("</details>")
    return "".join(parts) + "</article>"


def render(folder):
    report = json.loads((folder / "results.json").read_text())
    cases = {case["case"]: case for case in report["cases"]}
    if len(cases) != len(report["cases"]):
        raise ValueError("The report repeats a case name.")
    revision = next((r["build"]["revision"] for r in report.get("reproduce", [])
                     if r.get("build", {}).get("revision")), "unknown revision")
    passed = sum(case["passed"] is True for case in cases.values())
    parts = [PAGE, f'<small>LINCE · {escape(revision[:9])} · {passed}/{len(cases)} replays passed</small>',
             '<h1>Interface review</h1>',
             '<p>Each task needs every listed replay to pass. Look at the original frames to assess legibility, spacing and focus. Opening a Store entry only checks its initial state.</p>',
             '<nav>']
    for path, label in [("defaults/index.html", "Browse the Store"), ("inventory.md", "Read the inventory"),
                        ("results.json", "Driver results"), ("carriage.mechanism.json", "Carriage model")]:
        if (folder / path).is_file():
            parts.append(f'<a href="{path}">{label}</a>')
    parts.append('</nav><div class="grid">')
    sections = {}
    seen = set()
    for section, tasks in task_groups().items():
        complete = 0
        cards = []
        for task, names in tasks.items():
            keys = names.split()
            complete += all(cases.get(key, {}).get("passed") is True for key in keys)
            cards.extend(card(folder, key, task, cases.get(key)) for key in keys)
            seen.update(keys)
        parts.append(f'<aside><b>{complete}/{len(tasks)}</b>{escape(section)}</aside>')
        sections[section] = cards
    parts.extend(["</div>", FILTER])
    extra = [card(folder, key, "Additional replay", cases[key]) for key in cases if key not in seen]
    if extra:
        sections["Controls, themes and other checks"] = extra
    for section, cards in sections.items():
        parts.append(f'<section><h2>{escape(section)}</h2><div class="grid">')
        parts.extend(cards)
        parts.append('</div></section>')
    return "\n".join([*parts, SCRIPT])


if __name__ == "__main__":
    directory = Path(sys.argv[1])
    (directory / "index.html").write_text(render(directory))
