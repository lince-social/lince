"""Run the native requirements first. Retain glyph crops only on private headless renderers."""
import hashlib
import json
from pathlib import Path
import re
import subprocess

from verify import HEADLESS, require

FOLDER = Path(__file__).resolve().parents[3]/"crates/interface/cases"
SOURCES = ("protein-filter", "edit-panel", "edit-panel-narrow")
FIXTURES = (*SOURCES, "inspector", "selection")
MANDATORY = "protein_area_filter_visible_and_selectable"
GEOMETRY = ("edit_panel_usable_bounds", "edit_panel_usable_bounds_narrow")


def native(binary,home,env,out):
    # Exercise the bundled scripts at their original device sizes and scales.
    require(env["GEIST_HOST"] in HEADLESS and "WAYLAND_DISPLAY" not in env and "DISPLAY" not in env
            and "LINCE_WS110_PARK" not in env, "Native headless run must be isolated")
    report = out/"suite.json"
    with (out/"suite.log").open("wb") as log:
        result = subprocess.run(["timeout","-k","8","540",str(binary),"drive",
            "--suite","edit","--host","headless","--report",str(report),"--limit","160"],
            cwd=home,env=env,stdout=log,stderr=log)
    require(result.returncode==0,"Native requirements failed, inspect suite.json and suite.log")
    check_suite(json.loads(report.read_text()))


def check_suite(report):
    results = report["cases"]
    cases = {r["case"]:r for r in results}
    require(report["host"]=="headless" and report["suite"]=="edit" and not report["stopped"]
            and report["failed"]==0 and report["passed"]==report["total"]==len(cases)==len(results)
            and results and results[0]["case"]==MANDATORY and set(GEOMETRY)<=cases.keys(),
            "Missing mandatory Protein-first and edit geometry run")
    for name,rules,count in ((MANDATORY,{"protein-readable-text","protein-laboratory"},4),
                            (GEOMETRY[0],{"edit-panel-geometry"},2),(GEOMETRY[1],set(),2)):
        case = cases[name]
        require(case["passed"] and case["steps_run"]==case["steps_total"]==len(case["steps"])
                and rules<={r["id"] for r in case["rules"] or []},"Native mapping mismatch")
        paints = [s["detail"] for s in case["steps"] if s["step"].endswith(" painted")]
        require(len(paints)>=count and all(p.get("pixels",0)>=12 for p in paints),
                "Mandatory glyph checks did not read pixels")


def expanded(item):
    return [
        f'wait for button "Rules and models" in "{item}"',
        f'expect button "Rules and models" in "{item}" painted',
        f'click button "Rules and models" in "{item}"',
        f'wait for field "Behavior draft" in "{item}"',
        f'expect field "Behavior draft" in "{item}" painted',
        f'click button "Area membership and group motion" in "{item}"',
        f'wait for button "Filter by Records" in "{item}"',
        f'expect button "Filter by Records" in "{item}" painted',
        f'click button "Filter by Records" in "{item}"',
        f'wait for field "Area and group selectors" in "{item}" value "*subscription*"',
        f'expect field "Area and group selectors" in "{item}" painted',
        f'wait for label "Behavior status" in "{item}" value "Edit the Protein predicates*"',
        f'expect label "Behavior status" in "{item}" painted',
    ]


def case(plan):
    fixture = plan["fixture"]
    lines = ["case ws110_geist_" + plan["name"].replace("-", "_"),
             'data "shared-scene"', "output 1920x1080 scale 1", "timeout 15", "patience 0"]
    if fixture in SOURCES:
        orig = (FOLDER/(fixture+".case")).read_text().splitlines()
        lines += [s for s in orig if s.startswith("record ")]
        body = [s for s in orig if s and not s.startswith(("#","case ","covers ","tags ","output ","record ","snapshot "))]
        if fixture=="edit-panel":
            # The original tall scaled viewport runs in native(). Keep its
            # logical width and top bar inside the private 1080p output.
            body[body.index("usable 0 40 1000 1160")] = "usable 0 40 1000 1000"
        if fixture=="protein-filter":
            for existing,extra in (
                ('wait for button "Add a condition" in "Protein Castle"',
                 'expect button "Add a condition" in "Protein Castle" painted'),
                ('expect button "Text contains" shown','expect button "Text contains" painted'),
                ('expect field "Record kind" in "Protein Castle" value "plain"',
                 'expect field "Record kind" in "Protein Castle" painted')):
                body.insert(body.index(existing)+1,extra)
    elif fixture=="inspector":
        body = ['place "Laboratory"', 'wait for button "Geist" in "Laboratory"',
                'click button "Geist" in "Laboratory"', *expanded("Laboratory"),
                'click button "Add reading" in "Laboratory"',
                'wait for label "Behavior status" in "Laboratory" value "Draft changed*"',
                'click button "Validate" in "Laboratory"',
                'wait for label "Behavior status" in "Laboratory" value "Ready*"',
                'expect label "Behavior status" in "Laboratory" painted']
    elif fixture=="selection":
        body = ['place "Square"', 'wait for group "Square"', "usable 0 40 1920 1040",
                'edit on', 'wait for group "Edit panel"', 'click group "Square"',
                'click tab "Record properties" in "Item controls"',
                'expect tab "Record properties" in "Item controls" selected',
                'expect label "Selected item" in "Item controls" painted', *expanded("Item controls")]
        for width,height,expected in ((1920,1040,420),(360,600,360)):
            body.extend([f"usable 0 40 {width} {height}", 'expect group "Edit panel" left 0 within 0.1',
                         'expect group "Edit panel" top 40 within 0.1',
                         f'expect group "Edit panel" width {expected} within 0.1',
                         'expect group "Edit panel" above button "Done editing" gap 8 within 0.1',
                         'expect group "Edit panel" inside', 'expect button "Done editing" painted'])
        body.extend(['click button "Done editing"','wait gone group "Edit panel"'])
    else:
        raise ValueError("Unknown UI fixture")
    return "\n".join(lines + ["settle 10","resources",*body,"settle 10","resources",""])


def readback(plan,result,root,out):
    expected = [s for s in case(plan).splitlines() if s.endswith(" painted")]
    checks = [s for s in result["steps"] if s["step"].endswith(" painted")]
    require(expected and expected==[s["step"] for s in checks],"Missing UI glyph steps")
    if plan["host"] not in HEADLESS:
        require(all(set(s["detail"])=={"skipped"}
                    and s["detail"]["skipped"].startswith("this host gives no picture") for s in checks),
                "Unexpected readback from a nested compositor")
        return dict(checked_controls=len(checks),pixels_checked=False)
    glyphs = out/"glyphs"
    glyphs.mkdir(mode=0o700)
    manifest = []
    for i,s in enumerate(checks):
        detail = s["detail"]
        label = s["step"].split('"')[1]
        pic = Path(detail["crop"])
        require(detail["label"]==label and pic.name==f"fixture-label-{i}.png"
                and pic.is_file() and not pic.is_symlink() and pic.resolve().is_relative_to(root)
                and pic.stat().st_size<=1024*1024, "Unexpected label or non-private glyph file")
        from PIL import Image
        with Image.open(pic) as image:
            require(image.format=="PNG" and image.mode=="RGB" and list(image.size)==detail["size"]
                    and image.width<=1024 and image.height<=240
                    and image.width*image.height>=detail["pixels"]>=12,"Bad glyph evidence")
            image.verify()
        name = f"{i+1:02}-"+re.sub("[^a-z0-9]+","-",label.lower())+".png"
        data = pic.read_bytes()
        (glyphs/name).write_bytes(data)
        manifest.append(dict(file=name,step=s["step"],size=detail["size"],pixels=detail["pixels"],
                             background=detail["background"],sha256=hashlib.sha256(data).hexdigest()))
    (glyphs/"manifest.json").write_text(json.dumps(manifest,indent=2)+"\n")
    return dict(checked_controls=len(checks),pixels_checked=True,glyphs=manifest)
