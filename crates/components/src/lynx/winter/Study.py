import bpy, sys, math
import numpy as np
from math import pi, cos, sin
from pathlib import Path


def source(name):
    file = Path(__file__)
    if file.is_file():
        return (file.parent / (name + ".txt" if name == "Start here" else name)).read_text(encoding="utf-8")
    return bpy.data.texts[name].as_string()


if not bpy.app.background:
    raise RuntimeError("Use a background Blender session")
for name in ("Common.py", "Poses.py", "Cameras.py", "Daylight.py"):
    exec(compile(source(name), name, "exec"))
framed = {
    "standing": (1, -82.0, 2.6, 1.528, (0.0, -0.054, 0.432), 158.0, 1500, 1024),
    "walking": (109, -21.2, 3.4, 1.547, (0.03, -0.079, 0.427), 178.0, 1536, 1024),
    "profile": (109, -84.0, 2.28, 1.552, (0.0, -0.071, 0.431), 192.0, 1536, 1024),
    "reverse": (109, 91.0, 3.0, 1.578, (0.0, -0.064, 0.442), 171.0, 1536, 1024),
    "front": (1, 0.0, 4.6, 1.077, (0.0, -0.018, 0.431), 154.0, 1140, 1140),
    "back": (1, 172.0, 4.6, 1.077, (0.0, -0.018, 0.431), 154.0, 1140, 1140),
    "resting": (250, 56.6, 5.7, 1.566, (0.0, -0.056, 0.327), 168.0, 1512, 813),
    "side_rest": (250, 89.0, 2.71, 1.623, (0.0, -0.065, 0.313), 149.0, 1512, 817),
    "seated": (384, -50.7, 4.4, 1.459, (0.0, 0.0, 0.556), 182.0, 1024, 1344),
    "leap": (185, -91.7, 1.1, 2.18, (0.0, -0.024, 0.676), 181.0, 1536, 944),
    "swat": (156, 68.0, 1.9, 1.867, (0.0, -0.083, 0.42), 187.0, 1536, 953),
    "reach": (429, 36.0, 8.0, 1.968, (0.0, -0.076, 0.843), 173.0, 1024, 1536),
    "face": (109, -21.0, 4.0, 0.636, (-0.063, -0.510, 0.581), 175.0, 1102, 1034),
    "shoulder": (109, -70.0, 5.0, 0.389, (-0.122, -0.226, 0.565), 190.0, 1148, 891),
    "paws": (109, -39.0, 11.0, 0.544, (-0.024, -0.335, 0.154), 162.0, 1122, 914),
    "pads": (185, -52.0, -59.0, 0.573, (-0.074, -0.678, 0.493), 180.0, 1024, 873),
    "reverse_rest": (250, -94.0, 3.6, 1.623, (0.0, -0.065, 0.313), 149.0, 1512, 817),
    "rear_rest": (250, -148.0, 13.0, 1.393, (0.0, -0.065, 0.271), 164.0, 1436, 871),
    "side_sit": (384, 92.0, 2.7, 1.32, (0.0, 0.036, 0.501), 153.0, 1014, 1272),
    "rear_sit": (384, -131.0, 4.5, 1.32, (0.0, 0.051, 0.501), 163.0, 1014, 1272),
    "chest": (384, -2.0, 3.3, 1.316, (0.0, 0.049, 0.501), 172.0, 1014, 1272),
    "reverse_leap": (185, 92.0, 1.3, 2.195, (0.0, -0.051, 0.677), 151.0, 1536, 849),
    "approach": (185, 38.0, 6.8, 1.765, (0.0, -0.034, 0.667), 163.0, 1528, 1012),
    "rear_walk": (109, -136.0, 6.3, 1.451, (0.0, -0.070, 0.422), 162.0, 1458, 1062),
    "reverse_swat": (156, -90.0, 2.5, 1.812, (0.0, -0.136, 0.387), 166.0, 1536, 923),
    "rear_swat": (156, 131.0, 8.6, 1.67, (0.0, -0.117, 0.381), 158.0, 1448, 927),
    "side_reach": (429, 87.0, 4.0, 1.786, (0.0, -0.089, 0.792), 165.0, 1227, 1512),
    "reverse_reach": (429, -56.0, 7.7, 1.811, (0.0, -0.073, 0.799), 168.0, 1227, 1512),
}
for label, angle in [("flank", -88.0), ("coming", -28.0), ("leaving", -138.0)]:
    for j in range(29):
        framed[f"{label}_{j:02}"] = (507 + j, angle, 4.6, 1.56, (0.0, -0.02, 0.413), 164.0, 1024, 660)
artwork = ("01_walk", "02_rest", "03_leap", "04_seated", "05_swat", "06_reach")


def compose(name, scale):
    if name in artwork:
        i = artwork.index(name) + 1
        fig(i, anchor, scale=2 * scale)
        return i
    if name.startswith("face_"):
        i = int(name.split("_")[1])
        fig(i, anchor, "face", scale=scale * 1.63)
        return i
    frame, yaw, angle, span, target, lens, w, h = framed[name]
    scene.frame_set(frame)
    match([max(w, h) / span / 1000.0, yaw, angle, lens, w / 2.0, h / 2.0], w, h, target)
    scene.render.resolution_x = int(w * scale)
    scene.render.resolution_y = int(h * scale)
    return 0


exec(compile(source("Snow.py"), "Snow.py", "exec"))
s.cycles.seed = 574
s.cycles.use_animated_seed = False
s.render.image_settings.color_mode = "RGBA"


def passes(stage):
    if stage in ("clay", "silhouette"):
        m = D.materials.new("Anatomy")
        m.use_nodes = True
        bs = m.node_tree.nodes["Principled BSDF"]
        bs.inputs["Base Color"].default_value = (0.437, 0.437, 0.437, 1.0)
        bs.inputs["Roughness"].default_value = 0.81
        if stage == "silhouette":
            bs.inputs["Base Color"].default_value = (0.0, 0.0, 0.0, 1.0)
            bs.inputs["Specular IOR Level"].default_value = 0.0
            s.render.film_transparent = True
            s.cycles.use_denoising = False
            s.cycles.max_bounces = 0
            D.objects["Ground"].hide_render = True
        else:
            for ob in D.collections["Groom"].objects:
                ob.hide_render = True
            D.objects["Ear tufts and whiskers"].hide_render = True
        C.view_layer.material_override = m


def study():
    folder, stage, scale, quality, *views = sys.argv[sys.argv.index("--") + 1 :]
    if stage not in ("clay", "silhouette", "neutral", "snow") or not views:
        raise ValueError((stage, views))
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    passes(stage)
    for name in views:
        number = compose(name, float(scale))
        if stage == "snow":
            snowday(number, name)
        if name == "pads":
            D.objects["Ground"].hide_render = True
        s.cycles.samples = int(quality)
        s.render.filepath = str(folder / (stage + "-" + name + ".png"))
        bpy.ops.render.render(write_still=True)
        D.objects["Ground"].hide_render = stage == "silhouette"


study()
