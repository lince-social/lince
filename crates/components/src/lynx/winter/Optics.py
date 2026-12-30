import bpy, sys, math
from pathlib import Path
from mathutils import Vector


def source(name):
    file = Path(__file__)
    if file.is_file():
        return (file.parent / (name + ".txt" if name == "Start here" else name)).read_text(encoding="utf-8")
    return bpy.data.texts[name].as_string()


if not bpy.app.background:
    raise RuntimeError("Use a background Blender session")
for name in ("Common.py", "Cameras.py", "Daylight.py"):
    exec(compile(source(name), name, "exec"))


def comparison():
    folder, mode, scale, quality = sys.argv[sys.argv.index("--") + 1 :]
    if mode not in ("orbit", "key", "stride"):
        raise ValueError(mode)
    folder = Path(folder) / mode
    folder.mkdir(exist_ok=True, parents=True)
    s.render.resolution_x = int(820 * float(scale))
    s.render.resolution_y = int(556 * float(scale))
    s.render.image_settings.color_mode = "RGBA"
    s.cycles.samples = int(quality)
    s.cycles.seed = 792
    s.cycles.use_animated_seed = False
    s.cycles.use_adaptive_sampling = False
    target = (-0.116, -0.195, 0.48)
    material = D.node_groups["Winter silver • controls"]
    control = next(n for n in material.nodes if n.label == "Strength").outputs[0]
    saved = control.default_value
    count = 10 if mode == "stride" else 7
    key = D.objects["Key"]
    key.data.size = 1.09
    key.data.energy = 143.0
    D.objects["Sky"].data.energy = 39.0
    D.objects["Rim"].data.energy = 29.5
    D.objects["Bounce"].data.energy = 10.53
    try:
        for i in range(count):
            frame = 109
            yaw = -73.0
            azimuth = -64.0
            if mode == "stride":
                frame = 105 + i if i < 9 else 109
            if mode == "orbit":
                yaw += 9.0 * (i - 3)
            if mode == "key":
                azimuth += 26.0 * (i - 3)
            s.frame_set(frame)
            match([0.82 / 0.414, yaw, 6.0, 179.0, 410.0, 278.0], 820, 556, target)
            keypos = Vector(
                (2.38 * math.sin(math.radians(azimuth)), -2.38 * math.cos(math.radians(azimuth)), 1.79)
            )
            aim(key, Vector(target) + keypos, target)
            for tag, value in (("silver", 0.0), ("glint", saved)):
                control.default_value = value
                material.update_tag()
                C.view_layer.update()
                s.render.filepath = str(folder / f"{i:02}-{tag}.png")
                bpy.ops.render.render(write_still=True)
    finally:
        control.default_value = saved


comparison()
