import itertools
import sys
from pathlib import Path

import bmesh
import bpy
from mathutils import Vector
from mathutils.bvhtree import BVHTree

source, output = (Path(p).resolve() for p in sys.argv[sys.argv.index("--") + 1 :])
if not bpy.app.background or output.exists() or output.suffix != ".blend":
    raise ValueError("Use a new background output file")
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
print("Loaded", len(bones), "bones", len(body.data.vertices), "vertices", flush=True)


def shape_muzzle(points, faces):
    landmarks = [
        ((1, -635, 577), (0, 574)),
        ((0, -618, 567), (0, 570)),
        ((-9, -617, 558), (0, 560)),
    ]
    for side in (-1, 1):
        landmarks.extend([
            ((side * 12, -641, 581), (side * 14, 582)),
            ((side * 31, -630, 572), (side * 30, 572)),
            ((side * 30, -610, 558), (side * 28, 560)),
        ])

    def nearest(source):
        center = Vector(source) * 0.001
        index = min(range(len(points)), key=lambda i: (Vector(points[i]) - center).length_squared)
        if (Vector(points[index]) - center).length >= 0.006:
            raise ValueError(f"Missing muzzle landmark {source}")
        return index

    for source, (x, z) in landmarks:
        index = nearest(source)
        y = -644 + 0.8 * (582 - z) + 0.2 * abs(x)
        points[index] = list(Vector((x, y, z)) * 0.001)

    center = nearest((0, -634, 570))
    upper = nearest((30, -630, 572))
    lower = nearest((28, -621, 560))
    cheek = nearest((46, -619, 575))
    jaw = nearest((41, -598, 560))
    patch = {center, upper, lower, cheek, jaw}
    indices = [i for i, face in enumerate(faces) if patch.issuperset(face)]
    faces_to_match = [[center, lower, upper], [cheek, upper, lower], [cheek, lower, jaw]]
    for i, face in zip(indices, faces_to_match, strict=True):
        faces[i] = face


def reduce_body():
    mod = body.modifiers.new("Planes", "DECIMATE")
    mod.ratio = 1960 / (len(body.data.polygons) * 2)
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
        if p.z < 0.028:
            reach = (-0.300 if p.y < 0.0 else 0.314) - p.y
            sole = max(0.0, reach - 0.078) * 0.61
            p.z = max(sole, p.z - 0.0025 * max(0.0, 1.0 - p.z / 0.028))
        points.append(list(p))
        w = [
            (bones.index(groups[g.group]), g.weight)
            for g in v.groups
            if groups[g.group] in bones and g.weight > 0.001
        ]
        if p.z < 0.006:
            suffix = "_L" if p.x > 0.0 else "_R"
            if p.y < 0.0:
                pad, tip = "forepaw", "front_toes"
            else:
                pad, tip = "hindpaw", "hind_toes"
            r = max(0.0, min(1.0, (reach - 0.038) / 0.027))
            w = [(bones.index(pad + suffix), 1.0 - r), (bones.index(tip + suffix), r)]
        w = sorted((b for b in w if b[1] > 0.0001), key=lambda entry: -entry[1])[:4]
        total = sum(v for i, v in w)
        assert total > 0
        weights.append([(i, val / total) for i, val in w])
    mesh.calc_loop_triangles()
    faces = [list(t.vertices) for t in mesh.loop_triangles]
    return points, weights, faces


points, weights, faces = reduce_body()
shape_muzzle(points, faces)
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
def whisker(side, path):
    coords = []
    facets = [(0, 1, 2)]
    for (x, y, z), r in zip(path, (1.6, 1.1, 0.66)):
        i = len(coords)
        coords.extend([(x, y - r, z), (x, y + r / 2, z + r), (x, y + r / 2, z - r)])
        for j in range(3):
            a, b = i + j, i + (j + 1) % 3
            if i:
                facets.extend([(a - 3, b - 3, a), (a, b - 3, b)])
            if i == 6:
                facets.append((a, b, 9))
    coords.append(path[-1])
    piece(side, "head", coords, facets)


whisker_start = len(faces)
for side in (-1, 1):
    whisker(side, [(24, -617, 591), (55, -643, 601), (94, -645, 606), (131, -634, 603)])
    whisker(side, [(21, -625, 585), (56, -650, 588), (98, -655, 585), (143, -644, 573)])
    whisker(side, [(20, -624, 579), (49, -645, 574), (85, -651, 564), (118, -647, 545)])

eye_start = len(faces)
eye_profile = [
    (29, 644.44, 644.44),
    (31, 650.2, 653.6),
    (36, 653.0, 659.4),
    (39, 649.8, 662.2),
    (44, 648.0, 665.1),
    (49, 648.8, 666.8),
    (53, 651.7, 667.5),
    (56, 656.1, 667.7),
    (63, 664.7, 667.3),
    (73, 666.5, 666.5),
]
inner_x, inner_lower, inner_upper = eye_profile[1]
inner_z = (inner_lower + inner_upper) / 2
outer_x, outer_z, _ = eye_profile[-1]
blink_points = {}
for sign in [-1, 1]:
    pairs = []
    for offset, lower, upper in eye_profile:
        x = sign * offset
        t = (offset - inner_x) / (outer_x - inner_x)
        mid = lower if lower == upper else outer_z - (outer_z - inner_z) * (1 - t) ** 2

        def corner(z, x=x):
            return point((x, front(x, z) - 2.1, z), "head")

        low = corner(lower)
        high = corner(upper) if lower != upper else low
        blink_points[low] = blink_points[high] = (x, front(x, mid) + 0.55, mid)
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
whiskers = geometry.attributes.new("Whiskers", "BOOLEAN", "FACE")
for i in range(whisker_start, eye_start):
    whiskers.data[i].value = True
for face in geometry.polygons:
    face.material_index = int(face.index >= eye_start)
    face.use_smooth = False
print("Facets", len(points), len(faces), "triangles", eye_start, "body", flush=True)


def material(name, color, alpha=1.0, eye=False):
    m = bpy.data.materials.new(name)
    if not m.node_tree:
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
purple = (0.12477, 0.13287, 0.87962)
ghost = material("Ghost", purple, 0.10)
black = material("Obsidian", (0.003, 0.003, 0.004))
iris = material("Nocturnal Purple", purple, eye=True)
glow = material("Light", (1.0, 1.0, 1.0), eye=True)
geometry.materials.append(white)
geometry.materials.append(iris)
geometry.materials.append(iris)
for i in range(whisker_start, eye_start):
    geometry.polygons[i].material_index = 2
original = bpy.data.objects.new("White", geometry)
groups = [original.vertex_groups.new(name=key) for key in bones]
for j, row in enumerate(weights):
    for i, v in row:
        groups[i].add([j], v, "REPLACE")
original.shape_key_add(name="Open")
lids = original.shape_key_add(name="Blink")
for i, position in blink_points.items():
    lids.data[i].co = Vector(position) * 0.001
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
        ("White", white, iris, (0.118, 0.147, 0.19)),
        ("Ghost", ghost, glow, (0.012, 0.011, 0.029)),
        ("Black", black, glow, (0.47, 0.52, 0.56)),
    ]
):
    studio = bpy.data.scenes.new(label) if n else scene
    studio.name = label
    if n:
        studio.collection.objects.link(rig)
    cat = original.copy() if n else original
    cat.name = label
    cat.visible_shadow = label != "Ghost"
    for obj in [cat, camera, *lights]:
        studio.collection.objects.link(obj)
    for slot, mat in zip(cat.material_slots, [coat, eyes, iris if label == "White" else coat]):
        slot.link = "OBJECT"
        slot.material = mat
    studio.camera = camera
    studio.world = bpy.data.worlds.new(label)
    studio.world.color = background
    studio.render.resolution_x = 1440
    studio.render.resolution_y = 900
    studio.render.fps = 24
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
script = Path(__file__).resolve().with_name("Animate.py")
scope = {"__file__": str(script), "__name__": "facets"}
exec(compile(script.read_text(), str(script), "exec"), scope)
scope["rebuild"](output)
