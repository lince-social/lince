import itertools
import json
import sys
from pathlib import Path

import bmesh
import bpy
from mathutils import Vector
from mathutils.bvhtree import BVHTree

source, output = (Path(p).resolve() for p in sys.argv[sys.argv.index("--") + 1 :])
output.mkdir(parents=True, exist_ok=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
with bpy.data.libraries.load(str(source)) as (_, data):
    data.objects = ["Lynx Rig", "Body"]
rig, body = data.objects
scene.collection.objects.link(rig)
scene.collection.objects.link(body)
bones = [b.name for b in rig.data.bones]
rig.hide_viewport = False
rig.hide_set(False)
body.hide_viewport = False
body.hide_set(False)
body.modifiers.clear()
print("Loaded", len(bones), len(body.data.vertices), body.matrix_world, rig.matrix_world, flush=True)


def reduce_body():
    mod = body.modifiers.new("Planes", "DECIMATE")
    mod.ratio = 1240 / (len(body.data.polygons) * 2)
    mod.use_collapse_triangulate = True
    graph = bpy.context.evaluated_depsgraph_get()
    obj = body.evaluated_get(graph)
    mesh = obj.data
    points = []
    weights = []
    groups = [g.name for g in obj.vertex_groups]
    for v in mesh.vertices:
        p = v.co.copy()
        d = min(1, max(0, (p.y + 0.593) * 14), max(0, p.z * 14))
        p += v.normal * (0.001 + 0.006 * d)
        points.append(list(p))
        w = [
            (bones.index(groups[g.group]), g.weight)
            for g in v.groups
            if groups[g.group] in bones and g.weight > 0.001
        ]
        w = sorted(w, key=lambda entry: -entry[1])[:4]
        total = sum(v for i, v in w)
        assert total > 0
        weights.append([(i, val / total) for i, val in w])
    mesh.calc_loop_triangles()
    faces = [list(t.vertices) for t in mesh.loop_triangles]
    return points, weights, faces


points, weights, faces = reduce_body()
print(
    "Reduced",
    len(points),
    len(faces),
    [min(p[k] for p in points) for k in range(3)],
    [max(p[k] for p in points) for k in range(3)],
    flush=True,
)
bpy.data.objects.remove(body, do_unlink=True)

surface = BVHTree.FromPolygons(points, faces, all_triangles=True)


def point(p, bone):
    points.append([a * 0.001 for a in p])
    weights.append([(bones.index(bone), 1.0)])
    return len(points) - 1


def piece(sign, bone, coords, facets):
    ids = [point((sign * x, y, z), bone) for x, y, z in coords]
    for f in facets:
        faces.append([ids[k] for k in f])


for sign, label in [(1, "L"), (-1, "R")]:
    ear = "ear_" + label
    tip = "pencil_" + label
    piece(
        sign,
        ear,
        [
            (22, -510, 688),
            (104, -494, 659),
            (124, -468, 729),
            (118, -461, 813),
            (61, -513, 749),
            (49, -520, 705),
            (100, -503, 698),
            (112, -481, 784),
            (87, -468, 722),
            (79, -421, 719),
            (62, -440, 665),
        ],
        [
            (0, 1, 5),
            (1, 6, 5),
            (1, 2, 6),
            (2, 7, 6),
            (2, 3, 7),
            (3, 4, 7),
            (4, 5, 7),
            (4, 0, 5),
            (5, 6, 8),
            (6, 7, 8),
            (7, 5, 8),
            (0, 4, 9),
            (4, 3, 9),
            (3, 2, 9),
            (2, 1, 9),
            (1, 10, 9),
            (9, 10, 0),
            (10, 1, 0),
        ],
    )
    piece(
        sign,
        tip,
        [
            (104, -464, 790),
            (125, -470, 799),
            (115, -451, 792),
            (124, -451, 839),
            (135, -456, 839),
            (132, -445, 834),
            (153, -427, 883),
        ],
        [
            (0, 1, 2),
            (0, 1, 4),
            (4, 3, 0),
            (1, 2, 5),
            (5, 4, 1),
            (2, 0, 3),
            (3, 5, 2),
            (3, 4, 6),
            (4, 5, 6),
            (5, 3, 6),
        ],
    )
    piece(
        sign,
        tip,
        [(108, -466, 793), (119, -473, 802), (121, -453, 804), (120, -450, 855)],
        [(0, 1, 2), (0, 1, 3), (0, 2, 3), (1, 2, 3)],
    )
    piece(
        sign,
        "head",
        [
            (57, -545, 639),
            (85, -519, 687),
            (116, -472, 642),
            (128, -433, 535),
            (72, -491, 549),
            (117, -514, 599),
            (81, -414, 616),
        ],
        [
            (0, 1, 5),
            (1, 2, 5),
            (2, 3, 5),
            (3, 4, 5),
            (4, 0, 5),
            (0, 1, 6),
            (1, 2, 6),
            (2, 3, 6),
            (3, 4, 6),
            (4, 0, 6),
        ],
    )


def front(x, z):
    hit = surface.ray_cast((x * 0.001, -0.9, z * 0.001), (0.0, 1.0, 0.0))[0]
    if hit is None:
        raise ValueError((x, z))
    return hit[1] * 1000


piece(
    1,
    "head",
    [(-17, -642, 602), (17, -642, 602), (0, -645, 580), (0, -652, 597), (0, -622, 597)],
    [(0, 1, 3), (1, 2, 3), (2, 0, 3), (0, 1, 4), (1, 2, 4), (2, 0, 4)],
)
eye_start = len(faces)
for sign in [-1, 1]:
    pairs = []
    for k in range(10):
        t = k / 9
        x = sign * (21 + 49 * t)
        mid = 649 + 17 * t + 2 * t * t
        half = 4.65 * (4 * t * (1 - t)) ** 0.68

        def corner(z, x=x):
            return point((x, front(x, z) - 2.1, z), "head")

        low = corner(mid - half)
        high = corner(mid + half) if half else low
        pairs.append((low, high))
    for (a, b), (c, d) in itertools.pairwise(pairs):
        if a != b:
            faces.append([a, c, b] if sign > 0 else [b, c, a])
        if c != d:
            faces.append([b, c, d] if sign > 0 else [d, c, b])
geometry = bpy.data.meshes.new("Facets")
geometry.from_pydata(points, [], faces)
geometry.update()
bm = bmesh.new()
bm.from_mesh(geometry)
bmesh.ops.recalc_face_normals(bm, faces=list(bm.faces)[:eye_start])
bm.to_mesh(geometry)
bm.free()
for face in geometry.polygons:
    face.material_index = int(face.index >= eye_start)
    face.use_smooth = False
faces = [list(p.vertices) for p in geometry.polygons]
record = {
    "points": [[round(x, 6) for x in p] for p in points],
    "weights": [[[b, round(v, 6)] for b, v in row] for row in weights],
    "faces": faces,
    "bones": bones,
    "eyes": eye_start,
}
(output / "facets.json").write_text(json.dumps(record, separators=(",", ":")))
print("Facets", len(points), len(faces), "triangles", eye_start, "body", flush=True)


def material(name, color, alpha=1.0, eye=False):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    m.diffuse_color = (*color, alpha)
    nodes = m.node_tree.nodes
    p = nodes.get("Principled BSDF")
    p.inputs["Base Color"].default_value = (*color, 1.0)
    p.inputs["Roughness"].default_value = 0.55 if not eye else 0.85
    p.inputs["Specular IOR Level"].default_value = 0.16 if not eye else 0.0
    if eye and color[0] > 0.8:
        p.inputs["Emission Color"].default_value = (*color, 1.0)
        p.inputs["Emission Strength"].default_value = 1.2
    if alpha < 1.0:
        p.inputs["Alpha"].default_value = alpha
        m.use_transparency_overlap = False
        m.surface_render_method = "BLENDED"
    return m


white = material("Snow", (1.0, 1.0, 1.0))
ice = material("Ice", (0.57, 0.84, 1.0), 0.54)
black = material("Obsidian", (0.003, 0.003, 0.004))
night = material("Ink", (0.0, 0.0, 0.0), eye=True)
glow = material("Light", (1.0, 1.0, 1.0), eye=True)
geometry.materials.append(white)
geometry.materials.append(night)
original = bpy.data.objects.new("White", geometry)
groups = [original.vertex_groups.new(name=key) for key in bones]
for j, row in enumerate(weights):
    for i, v in row:
        groups[i].add([j], v, "REPLACE")
arm = original.modifiers.new("Motion", "ARMATURE")
arm.object = rig
rig.show_in_front = False
rig.display_type = "WIRE"
rig.hide_render = True
camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
camera.location = (-2.45, -3.2, 1.12)
camera.rotation_euler = (Vector((0.0, -0.03, 0.43)) - camera.location).to_track_quat("-Z", "Y").to_euler()
camera.data.type = "ORTHO"
camera.data.ortho_scale = 1.95
lights = []
for label, pos, power, size in [
    ("Daylight", (-2.3, -2.6, 3.3), 245.0, 2.2),
    ("Edge", (1.0, 2.0, 2.4), 193.0, 1.6),
    ("Fill", (2.2, -2.0, 1.6), 79.0, 2.4),
]:
    data = bpy.data.lights.new(label, "AREA")
    data.energy = power
    data.shape = "DISK"
    data.size = size
    light = bpy.data.objects.new(label, data)
    light.location = pos
    light.rotation_euler = (Vector((0.0, 0.0, 0.39)) - light.location).to_track_quat("-Z", "Y").to_euler()
    lights.append(light)

for n, (label, coat, eyes, background) in enumerate(
    [
        ("White", white, night, (0.118, 0.147, 0.19)),
        ("Ice", ice, night, (0.028, 0.09, 0.166)),
        ("Black", black, glow, (0.47, 0.52, 0.56)),
    ]
):
    studio = bpy.data.scenes.new(label) if n else scene
    studio.name = label
    if n:
        studio.collection.objects.link(rig)
    cat = original.copy() if n else original
    cat.name = label
    for obj in [cat, camera, *lights]:
        studio.collection.objects.link(obj)
    for slot, mat in zip(cat.material_slots, [coat, eyes]):
        slot.link = "OBJECT"
        slot.material = mat
    studio.camera = camera
    studio.world = bpy.data.worlds.new(label)
    studio.world.color = background
    studio.render.resolution_x = 1440
    studio.render.resolution_y = 900
    studio.render.fps = 24
    studio.frame_end = 595
    for track in rig.animation_data.nla_tracks:
        for strip in track.strips:
            studio.timeline_markers.new(
                strip.name.replace("_", " ").capitalize(), frame=int(strip.frame_start)
            )
    studio.frame_set(515)
    studio.view_layers[0].objects.active = cat
    for obj in [rig, camera, *lights]:
        obj.hide_set(True, view_layer=studio.view_layers[0])
for screen in bpy.data.screens:
    for area in screen.areas:
        if area.type == "VIEW_3D":
            space = area.spaces.active
            space.overlay.show_overlays = False
            space.shading.color_type = "MATERIAL"
            space.shading.light = "STUDIO"
            space.shading.show_cavity = True
            space.shading.cavity_type = "WORLD"
            space.region_3d.view_rotation = camera.rotation_euler.to_quaternion()
            space.region_3d.view_distance = 1.8
            space.region_3d.view_location = (0.0, -0.03, 0.421)
            space.region_3d.view_perspective = "ORTHO"
bpy.data.orphans_purge(do_recursive=True)
print([s.name for s in bpy.data.scenes], len(bpy.data.actions), len(bpy.data.meshes), flush=True)
bpy.context.preferences.filepaths.save_version = 0
bpy.ops.wm.save_as_mainfile(filepath=str(output / "lynx_facets.blend"), compress=True)
