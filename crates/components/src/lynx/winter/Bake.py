import argparse
import struct
import sys
from pathlib import Path

import bpy
import numpy as np
from mathutils.bvhtree import BVHTree


def read(collection, prop, count, kind=np.float32):
    result = np.empty((len(collection), count), kind)
    collection.foreach_get(prop, result.ravel())
    return result


def attribute(mesh, name, size=3):
    return read(mesh.attributes[name].data, "vector" if size == 3 else "value", size)


def triangles(mesh):
    mesh.calc_loop_triangles()
    return read(mesh.loop_triangles, "vertices", 3, np.int32)


def color(mesh):
    data = mesh.color_attributes["Coat"]
    if data.domain != "POINT":
        raise ValueError("Coat must store a color per vertex")
    return read(data.data, "color_srgb", 4)[:, :3].copy()


def octahedral(unit):
    p = unit / np.maximum(np.sum(abs(unit), axis=1, keepdims=True), 1.0e-8)
    back = p[:, 2] < 0.0
    x, y = p[back, :2].T
    p[back, :2] = (1.0 - np.abs(np.stack([y, x], -1))) * np.where(p[back, :2] < 0.0, -1.0, 1.0)
    return np.rint(np.clip(p[:, :2], -1.0, 1.0) * 127.0).astype(np.int8)


def encode(v, scale, dtype=np.uint8):
    lo, hi = np.iinfo(dtype).min, np.iinfo(dtype).max
    if not np.isfinite(v).all():
        raise ValueError("Non-finite vertex")
    return np.rint(np.clip(v * scale, lo, hi)).astype(dtype)


def block(*parts):
    return np.column_stack([np.ascontiguousarray(a).view(np.uint8).reshape(len(a), -1) for a in parts])


class Surface:
    def __init__(self, positions, faces):
        self.points = positions
        self.faces = faces
        self.search = BVHTree.FromPolygons(positions.tolist(), faces.tolist(), all_triangles=True)

    def project(self, points):
        hits = [self.search.find_nearest(p) for p in points.tolist()]
        ix = np.array([h[2] for h in hits], np.int32)
        closest = np.array([h[0][:] for h in hits], np.float64)
        a, b, c = self.points[self.faces[ix]].transpose(1, 0, 2).astype(np.float64)
        e, f, p = b - a, c - a, closest - a

        def dot(x, y):
            return (x * y).sum(1)

        ee, ef, ff, ep, fp = dot(e, e), dot(e, f), dot(f, f), dot(e, p), dot(f, p)
        inv = 1.0 / np.maximum(ee * ff - ef**2, 1.0e-30)
        u = (ff * ep - ef * fp) * inv
        v = (ee * fp - ef * ep) * inv
        weights = np.clip(np.stack([1.0 - u - v, u, v], axis=1), 0.0, 1.0)
        weights /= weights.sum(1, keepdims=True)
        residual = np.linalg.norm(points - closest, axis=1) * 1000.0
        print(
            "Transfer error in mm, median, p95, p99 and max",
            np.round(np.percentile(residual, [50, 95, 99, 100]), 3),
            flush=True,
        )
        return ix, weights.astype(np.float32)


def simplify(mesh, ratio):
    copy = bpy.data.objects.new("Coat proxy", mesh)
    bpy.context.scene.collection.objects.link(copy)
    mod = copy.modifiers.new("Simplify", "DECIMATE")
    mod.ratio = ratio
    mod.use_collapse_triangulate = True
    graph = bpy.context.evaluated_depsgraph_get()
    reduced = copy.evaluated_get(graph).data
    pos = read(reduced.vertices, "co", 3)
    faces = triangles(reduced)
    bpy.data.objects.remove(copy, do_unlink=True)
    if max(len(pos), len(faces)) >= 65536:
        raise ValueError("The surface needs 16-bit vertex and triangle indices")
    return Surface(pos, faces)


class Coat:
    def __init__(self, animal):
        self.animal = animal
        mesh = animal.data
        rest = read(mesh.vertices, "co", 3)
        source = Surface(rest, triangles(mesh))
        proxy = simplify(mesh, 0.0462)
        ix, weights = source.project(proxy.points)
        self.support = source.faces[ix]
        self.weights = weights[:, :, None]
        self.faces = proxy.faces.astype("<u2")
        roots = bpy.data.objects["Guard hairs"].data
        self.guides = self.groom(roots, proxy)
        pigment = self.sample(color(mesh))
        self.base = block(encode(pigment, 255.0), self.loft)
        print(
            "Surface",
            len(self.base),
            "vertices",
            len(self.faces),
            "faces",
            len(self.guides),
            "locks",
            flush=True,
        )

    def sample(self, v):
        return (v[self.support] * self.weights).sum(1)

    def groom(self, mesh, surface):
        position = read(mesh.vertices, "co", 3)
        ix, w = surface.project(position)
        blend = encode(w, 255.0)
        blend[np.arange(len(blend)), w.argmax(1)] = (
            blend[np.arange(len(blend)), w.argmax(1)].astype(np.int32) + 255 - blend.sum(1, dtype=np.int32)
        ).astype(np.uint8)
        shape = attribute(mesh, "Shape")
        nap = attribute(mesh, "Nap")
        dye = attribute(mesh, "Dye")
        cream = attribute(mesh, "Cream")

        def average(v):
            indices = surface.faces[ix].ravel()
            weights = w.ravel()
            count = np.bincount(indices, weights=weights, minlength=len(surface.points))
            value = np.bincount(indices, weights=weights * np.repeat(v, 3), minlength=len(surface.points))
            return value / np.maximum(0.001, count)

        loft = average(shape[:, 0] * (shape[:, 2] + 0.095))
        tone = average(dye[:, 0] - 0.14 * dye[:, 1])
        self.loft = block(encode(loft, 5000.0), encode(tone, 255.0), encode(average(cream[:, 0]), 255.0))
        if not (blend.sum(1) == 255).all():
            raise ValueError("Invalid hair anchor")
        return block(
            ix.astype("<u2"),
            blend[:, :2],
            encode(shape, [2500.0, 470000.0, 255.0]),
            encode(nap, [89.0, 49.0, 49.0], np.int8),
            encode(dye, 255.0),
            encode(cream, 255.0),
        )

    def pose(self, graph):
        mesh = self.animal.evaluated_get(graph).data
        xyz = self.sample(read(mesh.vertices, "co", 3))
        if not np.isfinite(xyz).all() or np.max(abs(xyz)) >= 3.999:
            raise ValueError("Pose outside the four metre cube")
        normals = octahedral(self.sample(attribute(mesh, "Facing")))
        growth = octahedral(self.sample(attribute(mesh, "Growth")))
        tension = encode(self.sample(attribute(mesh, "Stretch", 1)), 15.0).clip(0, 15)
        fold = encode(self.sample(attribute(mesh, "Fold", 1)), 15.0).clip(0, 15)
        return xyz, block(encode(xyz, 8192.0, "<i2"), normals, growth, (fold << 4) | tension)


def rigid(obj, indices):
    groups = [indices.get(g.name) for g in obj.vertex_groups]
    ids = np.empty(len(obj.data.vertices), np.uint8)
    for i, vertex in enumerate(obj.data.vertices):
        weights = [
            groups[w.group] for w in vertex.groups if w.weight > 0.999 and groups[w.group] is not None
        ]
        if len(weights) != 1:
            raise ValueError(f"Expected one attachment for {obj.name} vertex {i}")
        ids[i] = weights[0]
    return ids


def features(indices):
    records = []
    faces = []
    count = 0
    for key in ("Face and ears", "Eyes"):
        obj = bpy.data.objects[key]
        m = obj.data
        surface = bpy.data.objects["Corneal film"].data if key == "Eyes" else m
        if len(surface.vertices) != len(m.vertices):
            raise ValueError("Iris and cornea need a common grid")
        v = read(surface.vertices, "co", 3)
        normals = octahedral(read(surface.vertices, "normal", 3))
        group = rigid(obj, indices)
        f = triangles(m)
        kind = np.full(len(v), 4, np.uint8)
        if key != "Eyes":
            slot = read(m.loop_triangles, "material_index", 1, np.int32)[:, 0]
            materials = ["Skin", "Pinna", "Lid", "Rhinarium"]
            lookup = np.asarray([materials.index(mat.name) for mat in m.materials])
            kind[f] = lookup[slot, None]
        records.append(block(encode(v, 32767.0, "<i2"), normals, encode(color(m), 255.0), group, kind))
        faces.append(f + count)
        count += len(v)
    if count >= 65536:
        raise ValueError("Use fewer than 65536 facial vertices")
    return np.concatenate(records), np.concatenate(faces).astype("<u2")


def filaments(indices):
    obj = bpy.data.objects["Ear tufts and whiskers"]
    m = obj.data
    p = read(m.vertices, "co", 3)
    rgb = color(m)
    groups = [indices.get(group.name) for group in obj.vertex_groups]

    def attachment(vertex):
        active = [
            groups[w.group]
            for w in m.vertices[int(vertex)].groups
            if w.weight > 0.999 and groups[w.group] is not None
        ]
        if len(active) != 1:
            raise ValueError("Check whisker and ear attachments")
        return active[0]

    if len(m.loops) != len(m.polygons) * 4:
        raise ValueError("Expected strips and ring lofts")
    faces = read(m.loops, "vertex_index", 1, np.int32).reshape(-1, 4)
    shift = faces.min(axis=1)[1:] > np.maximum.accumulate(faces.max(axis=1))[:-1]
    starts = faces[np.r_[True, shift]]
    base = starts[:, 0]
    ring = np.abs(starts[:, 3] - base)
    n = np.diff(np.r_[base, len(p)])
    if np.any(n % ring) or np.min(n // ring) < 3 or not np.all(np.isin(ring, [2, 3, 4, 6])):
        raise ValueError("Broken filament topology")
    output = []
    for stride, steps in np.unique(np.stack([ring, n // ring], axis=1), axis=0):
        keep = (ring == stride) & (n == stride * steps)
        entry = base[keep]
        grid = entry[:, None, None] + np.arange(stride * steps).reshape(1, steps, stride)
        points = p[grid].mean(2)
        radius = np.linalg.norm(p[entry] - points[:, 0], axis=1)
        tint = rgb[grid].mean(2)
        typ = 2 if stride == 6 else 1 if stride == 4 else 0
        samples = 9 if typ == 2 else 5 if typ == 1 else 3
        k = np.rint(np.linspace(0, steps - 1, samples)).astype(int)
        root = np.asarray([attachment(i) for i in entry], np.uint8)
        end = np.asarray([attachment(i) for i in grid[:, -1, 0]], np.uint8)
        if typ == 2:
            if (
                np.any(root != indices["head"])
                or not np.isin(end, [indices["vibrissa_R"], indices["vibrissa_L"]]).all()
            ):
                raise ValueError("Whiskers should root at the head and end in the fan")
        elif not np.array_equal(root, end):
            raise ValueError("Separate ear filaments by attachment")
        output.append(
            block(
                end,
                encode(radius, 360000.0),
                np.full(len(entry), typ, np.uint8),
                encode(tint[:, 0], 255.0),
                encode(tint[:, steps // 2], 255.0),
                encode(tint[:, -1], 255.0),
                encode(points[:, k, :].reshape(len(entry), -1), 32767.0, "<i2"),
            )
        )
    return sum(map(len, output)), b"".join(s.tobytes() for s in output)


def reduce_frames(samples, starts, important):
    times = np.asarray(sorted(samples))
    if len(times) < 2:
        raise ValueError("Need two or more poses")
    known = np.r_[np.asarray(starts[:-1]), np.asarray(starts[1:]) - 1, important, times[0], times[-1]]
    keep = set(np.intersect1d(times, known).tolist())

    def split(a, b):
        if b - a < 2:
            return
        pa, pb = samples[a][0], samples[b][0]
        t = times[(times > a) & (times < b)]
        limit = 0.00081
        mid = None
        for i in t:
            x = (int(i) - a) / (b - a)
            delta = samples[i][0] - (pa + x * (pb - pa))
            q = np.square(delta).sum(1)
            value = max(q.max() ** 0.5, 4.0 * np.mean(q) ** 0.5)
            if value > limit:
                limit = value
                mid = int(i)
        if mid is not None:
            keep.add(mid)
            split(a, mid)
            split(mid, b)

    initial = sorted(keep)
    for a, b in zip(initial[:-1], initial[1:]):
        split(a, b)
    keep = sorted(keep)
    worst = 0.0
    for a, b in zip(keep, keep[1:]):
        if b - a > 1:
            for t in times[(times > a) & (times < b)]:
                est = samples[a][0] + ((t - a) / (b - a)) * (samples[b][0] - samples[a][0])
                worst = max(worst, float(np.max(np.linalg.norm(est - samples[int(t)][0], axis=1))))
    if worst > 0.000812:
        raise ValueError("Check motion sampling")
    print(f"Maximum frame interpolation error {worst * 1000:.3f} mm", flush=True)
    return keep


def controls():
    nodes = bpy.data.node_groups["Winter silver • controls"].nodes

    def param(k):
        return nodes[k].outputs[0].default_value

    values = [param(k) for k in ("Strength", "Eligible fraction", "Roughness", "Tension gain")]
    values.extend(param(k)[i] for k in ("Plum", "Violet") for i in range(3))
    return values


def export(target, study=False):
    if target.resolve() == Path(bpy.data.filepath).resolve():
        raise ValueError("Choose a binary output file separate from the project")
    scene = bpy.context.scene
    body = bpy.data.objects["Body"]
    rig = bpy.data.objects["Lynx Rig"]
    for o in list(scene.objects):
        if o not in (body, rig):
            o.hide_viewport = True
    bpy.context.view_layer.update()
    bones = list(rig.pose.bones)
    indices = {b.name: i for i, b in enumerate(bones)}
    names = [
        "Idle",
        "Walk",
        "Swat",
        "Jump",
        "Lie down",
        "Rest",
        "Get up",
        "Seated",
        "High swat",
        "Snow walk",
    ]
    starts = [scene.timeline_markers[n].frame for n in names] + [scene.frame_end + 1]
    if starts[0] != 1 or any(a >= b for a, b in zip(starts, starts[1:])) or scene.frame_end >= 65535:
        raise ValueError("Keep all ten motions in order starting at frame one")
    if scene.render.fps_base != 1.0 or not 0 < len(bones) <= 256:
        raise ValueError("Need an integer rate and at most 256 joints")
    inverse = [b.bone.matrix_local.inverted() for b in bones]
    attachments = bytearray()
    for b in bones:
        name = b.name.encode("utf8")
        if len(name) > 63:
            raise ValueError("Bone name longer than 63 bytes")
        data = list(b.bone.head_local) + list(b.bone.tail_local)
        attachments += struct.pack("<64s6f", name, *data)
    optics = controls()
    vertices, indices3 = features(indices)
    count, lines = filaments(indices)
    print(
        "Detail",
        len(vertices),
        "points",
        len(indices3),
        "triangles",
        count,
        "filaments",
        len(lines),
        "bytes",
        flush=True,
    )
    coat = Coat(body)
    marks = [109, 156, 185, 250, 384, 429, 507, 536, 565]
    frames = sorted({1, *marks, scene.frame_end}) if study else list(range(1, scene.frame_end + 1))
    tracks = np.zeros((scene.frame_end, len(bones), 3, 4), dtype="<f4")
    samples = {}
    graph = bpy.context.evaluated_depsgraph_get()
    start = 1
    for frame in frames:
        scene.frame_set(frame)
        for i, b in enumerate(bones):
            tracks[frame - 1, i] = (b.matrix @ inverse[i])[:3]
        if study:
            tracks[start - 1 : frame - 1] = tracks[frame - 1]
        start = frame + 1
        samples[frame] = coat.pose(graph)
        if frame in marks or frame % 50 == 0:
            print(frame, "frames", flush=True)
    if not np.isfinite(tracks).all():
        raise ValueError("Invalid armature transform")
    keep = reduce_frames(samples, starts, marks)
    header = struct.pack(
        "<4sHH11H10f7I",
        b"LYX5",
        len(bones),
        scene.render.fps,
        *starts,
        *optics,
        len(coat.base),
        len(coat.faces),
        len(coat.guides),
        len(vertices),
        len(indices3),
        count,
        len(keep),
    )
    target.parent.mkdir(exist_ok=True, parents=True)
    output = target.with_name(target.name + ".tmp")
    with output.open("xb") as out:
        out.write(header)
        out.write(attachments)
        for a in (tracks, coat.base, coat.faces, coat.guides, vertices, indices3):
            out.write(a.tobytes())
        out.write(lines)
        out.write(np.array(keep, dtype="<u2").tobytes())
        for k in keep:
            out.write(samples[k][1].tobytes())
    output.replace(target)
    print(
        f"{target.name} {target.stat().st_size} bytes, {len(bones)} joints, {len(keep)} of {len(frames)} mesh samples",
        flush=True,
    )


if __name__ == "__main__":
    if not bpy.app.background:
        raise RuntimeError("Run from Blender in background mode")
    parser = argparse.ArgumentParser()
    parser.add_argument("target", type=Path)
    parser.add_argument(
        "--study", action="store_true", help="Export only the reference frames for inspection"
    )
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :])
    export(args.target, args.study)
