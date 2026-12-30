import bpy, sys, numpy as np
from pathlib import Path

D = bpy.data


def source(name):
    file = Path(__file__)
    if file.is_file():
        return (file.parent / (name + ".txt" if name == "Start here" else name)).read_text(encoding="utf-8")
    return bpy.data.texts[name].as_string()


def embed(data):
    for name, body in data.items():
        block = D.texts.new(name)
        block.write(body)
        block.use_fake_user = True
        block.cursor_set(0)


if not bpy.app.background:
    raise RuntimeError("Run from a background Blender session with a new output path")
base, target = [Path(x).resolve() for x in sys.argv[sys.argv.index("--") + 1 :]]
if not base.is_file() or target.exists() or target.suffix != ".blend":
    raise ValueError("Supply the original V1 file and an unused .blend filename")
stages = (
    ("Poses.py", "Kinematics.py", "Rig.py"),
    ("Volume.py",),
    (
        "Poses.py",
        "Face.py",
        "Cameras.py",
        "Daylight.py",
        "Finish.py",
        "GroomTargets.py",
        "Fur.py",
        "Materials.py",
        "Studio.py",
    ),
)
parts = ["Start here", "Rebuild.py", "Common.py", "Study.py", "Checks.py", "Snow.py", "Optics.py"]
parts.extend(name for group in stages for name in group)
blocks = {name: source(name) for name in dict.fromkeys(parts)}
if not D.filepath or not all(D.images.get(k) for k in ("Winter reference", "Winter fleece")):
    raise ValueError("Load the V3 or V4 project to provide the two packed references")
project = D.filepath
bpy.ops.wm.open_mainfile(filepath=str(base), load_ui=False)
if "Seated" in D.scenes[0].timeline_markers or "Winter guards" in D.objects:
    raise ValueError("Use lynx.blend as the source")
with D.libraries.load(project, link=False) as (original, new):
    new.images = ["Winter reference", "Winter fleece"]
for image in new.images:
    if not image or not image.packed_file:
        raise ValueError("Restore the two packed references before rebuilding")
    image.use_fake_user = True
embed(blocks)
for group in stages:
    scope = {"__name__": "__main__"}
    for module in ("Common.py", *group):
        exec(compile(blocks[module], module, "exec"), scope)
    bpy.context.view_layer.update()
bpy.context.preferences.filepaths.save_version = 0
target.parent.mkdir(parents=True, exist_ok=True)
bpy.ops.wm.save_as_mainfile(filepath=str(target), compress=True)
