import io
import struct
import sys
from pathlib import Path

import bpy
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree


def grab(mesh, names):
    p = np.array([tuple(v.co) for v in mesh.vertices], dtype=float)
    w = np.zeros((len(p), len(names)))
    for v in mesh.vertices:
        for item in v.groups:
            if item.group < len(names):
                w[v.index, item.group] = item.weight
    mesh.calc_loop_triangles()
    f = np.array([tuple(t.vertices) for t in mesh.loop_triangles])
    return p, w, f


def normalized(w):
    ids = np.argsort(-w, axis=1, kind="stable")[:, :4]
    values = np.take_along_axis(w, ids, axis=1)
    if np.min(values.sum(axis=1)) < 1.0e-6:
        raise ValueError("Unbound vertex")
    values = values * (255.0 / values.sum(axis=1))[:, None]
    result = np.floor(values).astype(int)
    order = np.argsort(result - values, axis=1)
    for i, missing in enumerate(255 - result.sum(axis=1)):
        result[i, order[i, :missing]] += 1
    return ids, result


def collapse(p, w, f, names, budget):
    mesh = bpy.data.meshes.new("Reduction")
    mesh.from_pydata(p.tolist(), [], f.tolist())
    mesh.update()
    obj = bpy.data.objects.new("Reduction", mesh)
    bpy.context.scene.collection.objects.link(obj)
    for b, name in enumerate(names):
        g = obj.vertex_groups.new(name=name)
        for i in np.flatnonzero(w[:, b] > 0.00001):
            g.add([int(i)], float(w[i, b]), "REPLACE")
    cost = obj.vertex_groups.new(name="Silhouette")
    for i, (x, y, z) in enumerate(p):
        cost.add(
            [i],
            0.27 if z < 0.085 else 0.64 if y < -0.534 or z > 0.655 or 0.12 < z < 0.18 else 1.0,
            "REPLACE",
        )
    m = obj.modifiers.new("Reduce", "DECIMATE")
    m.vertex_group = cost.name
    m.vertex_group_factor = 0.0014
    m.ratio = budget / len(f)
    m.use_collapse_triangulate = True
    out = grab(obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).data, names)
    bpy.data.objects.remove(obj, do_unlink=True)
    bpy.data.meshes.remove(mesh)
    return out


def remap(t):
    indices, mapping = np.unique(t.flatten(), return_inverse=True)
    return indices, mapping.reshape(-1, 3)


def torso_faces(p, f):
    parent = np.arange(len(p))

    def root(i):
        while i != parent[i]:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    for a, b, c in f:
        anchor = root(a)
        parent[root(b)] = anchor
        parent[root(c)] = anchor
    parts = np.array([root(i) for i in f[:, 0]])
    return parts == np.bincount(parts).argmax()


def levels(cat, names):
    mesh = cat.data
    p, w, f = grab(mesh, names)
    if len(mesh.polygons) != len(f):
        raise ValueError("Triangulate the editable mesh before export")
    eye = np.array([m.material_index == 1 for m in mesh.polygons])
    whiskers = mesh.attributes.get("Whiskers")
    close = np.array([item.value for item in whiskers.data]) if whiskers else np.zeros_like(eye)
    full = np.vstack((f[~eye & ~close], f[close], f[eye]))
    eyes = int(eye.sum())
    count = len(f) - eyes
    closed = np.array([tuple(v.co) for v in mesh.shape_keys.key_blocks["Blink"].data])
    yield p, w, full, closed - p, count
    f = np.vstack((f[~eye & ~close], f[eye]))
    main = torso_faces(p, f)
    animal, body = remap(f[main])
    detail, accents = remap(f[~main])
    border = len(accents) - eyes
    lids = np.unique(accents[border:])
    for budget in [1162, 682]:
        down, weights, tri = collapse(p[animal], w[animal], body, names, budget - len(accents))
        surface = BVHTree.FromPolygons(down, tri, all_triangles=True)
        tips = p[detail].copy()
        delta = np.zeros_like(tips)

        def face(x, z):
            hit = surface.ray_cast((x, -0.95, z), (0.0, 1.0, 0.0))[0]
            if hit is None:
                raise ValueError("Eye escaped the face")
            return hit.y

        for i in lids:
            x, _, z = tips[i]
            mid = closed[detail[i], 2]
            tips[i, 1] = face(x, z) - (0.0032 if budget > 850 else 0.0046)
            delta[i, 1] = face(x, mid) + 0.0007 - tips[i, 1]
            delta[i, 2] = mid - z
        y = down[:, 1]
        distance = np.where(y < 0.0, -0.30, 0.314) - y
        sole = down[:, 2] < 0.03
        heel = np.maximum(0.0, (distance[sole] - 0.078) * 0.61)
        down[sole, 2] = np.maximum(heel, np.where(down[sole, 2] < 0.005, 0.0, down[sole, 2] - 0.0018))
        yield (
            np.vstack([down, tips]),
            np.vstack([weights, w[detail]]),
            np.vstack([tri, len(down) + accents]),
            np.vstack([np.zeros_like(down), delta]),
            len(tri) + border,
        )


def vertex_bytes(mesh, remap):
    p, w, f, delta, body = mesh
    if len(p) > 65535 or np.max(abs(p)) >= 1.0:
        raise ValueError("Vertex range")
    ids, weights = normalized(w)
    data = np.empty(
        len(p), dtype=[("pos", "<i2", 3), ("joint", "u1", 4), ("weight", "u1", 4), ("lids", "i1", 2)]
    )
    data["pos"] = np.rint(p * 32767)
    data["joint"] = remap[ids]
    data["weight"] = weights
    data["lids"] = np.rint(delta[:, 1:] * 8192.0).clip(-127, 127)
    assert data.dtype.itemsize == 16
    print("Mesh", len(p), "vertices", len(f), "triangles", "body", body, flush=True)
    return struct.pack("<3H", len(p), len(f), body) + data.tobytes() + f.astype("<u2").tobytes()


UNITS = np.array([16384.0] * 3 + [32767.0] * 4 + [16384.0] * 3)


def sparse(samples, radii, pinned, tolerance):
    n, count, _ = samples.shape
    factors = np.array([[1.0] * 3 + [r * 2.0] * 4 + [r] * 3 for r in radii])
    cols = np.arange(count)
    time = np.arange(n)[:, None]
    keep = np.zeros((n, count), dtype=bool)
    keep[pinned, :] = True
    for _ in range(25):
        fi, joint = np.nonzero(keep)
        idx = np.lexsort((fi, joint))
        fi, joint = fi[idx], joint[idx]
        previous = np.r_[0, np.diff(joint) == 0].astype(bool)
        following = np.r_[np.diff(joint) == 0, False]
        here = samples[fi, joint]
        d0 = (fi - np.roll(fi, 1))[:, None].clip(1)
        d1 = (np.roll(fi, -1) - fi)[:, None].clip(1)
        before = (here - np.roll(here, 1, axis=0)) / d0
        after = (np.roll(here, -1, axis=0) - here) / d1
        slopes = (before * d1 + after * d0) / (d0 + d1)
        slopes[~previous | ~following] = 0.0
        velocity = np.zeros_like(samples)
        velocity[fi, joint] = slopes
        left = np.maximum.accumulate(np.where(keep, time, 0), axis=0)
        right = np.minimum.accumulate(np.where(keep, time, n - 1)[::-1], axis=0)[::-1]
        span = (right - left)[..., None]
        t = (time - left)[..., None] / np.maximum(span, 1)
        a = samples[left, cols]
        b = samples[right, cols]
        estimate = (
            a
            + (b - a) * t * t * (3.0 - 2.0 * t)
            + span * t * (1.0 - t) * ((1.0 - t) * velocity[left, cols] - t * velocity[right, cols])
        )
        err = (estimate - samples) * factors
        norm = np.einsum("ijk,ijk->ij", err, err)
        if np.all(norm <= tolerance**2):
            return keep, np.sqrt(norm)
        worst = np.zeros_like(norm)
        np.maximum.at(worst, (left, cols), norm)
        keep |= (norm > tolerance**2) & (norm >= worst[left, cols])
    raise ValueError("Unresolved pose interpolation")


def matrices(scene, rig, names, centers, frames):
    bind = [
        (rig.pose.bones[k], rig.data.bones[k].matrix_local.inverted(), Vector(c))
        for k, c in zip(names, centers)
    ]
    samples = np.empty((frames + 1, len(names), 10))
    blink = bpy.data.meshes["Facets"].shape_keys.key_blocks["Blink"]
    lids = []
    for i in range(frames + 1):
        scene.frame_set(i + 1)
        lids.append(round(255 * blink.value))
        for dest, (joint, inv, center) in zip(samples[i], bind):
            transform = joint.matrix @ inv
            _, quat, scale = transform.decompose()
            dest[:3] = transform @ center
            dest[3:7] = quat
            dest[7:] = scale
    q = samples[:, :, 3:7]
    flip = np.einsum("bci,bci->bc", q[1:], q[:-1]) < 0.0
    q[1:] *= np.cumprod(np.where(flip, -1.0, 1.0), axis=0)[..., None]
    samples[:, :, 7:] -= 1.0
    packed = np.rint(samples * UNITS)
    if not np.isfinite(packed).all() or np.max(abs(packed)) > 32767:
        raise ValueError("Motion exceeds playback range")
    return packed.astype("<i2"), bytes(lids)


def blocks(keys):
    delta = np.diff(keys.astype("<i2"), axis=0, prepend=np.zeros_like(keys[:1], dtype="<i2")).astype(
        np.int32
    )
    encoded = (delta << 1) ^ (delta >> 15)
    groups = np.pad(encoded, ((0, -len(keys) % 8), (0, 0))).reshape(-1, 8, keys.shape[1])
    data = bytearray()
    for group in groups:
        for channel in group.T.tolist():
            bits = max(channel).bit_length()
            data.append(bits)
            packed = sum(value << (i * bits) for i, value in enumerate(channel))
            data.extend(packed.to_bytes(bits, "little"))
    return data


def save(output):
    scene = bpy.context.scene
    rig = bpy.data.objects["Lynx Rig"]
    cat = bpy.data.objects["White"]
    groups = [g.name for g in cat.vertex_groups]
    meshes = list(levels(cat, groups))
    skeleton = {
        "head",
        "pelvis",
        "chest",
        "spine",
        "ribcage",
        "forepaw_R",
        "forepaw_L",
        "hindpaw_R",
        "hindpaw_L",
    }
    full, weights, _, _, _ = meshes[0]
    active = np.array([i for i, k in enumerate(groups) if k in skeleton or weights[:, i].max() > 0.0])
    remapping = np.zeros(len(groups), dtype=int)
    remapping[active] = np.arange(len(active))
    names = [groups[i] for i in active]
    sizes = weights[:, active].sum(axis=0)[:, None]
    centers = weights[:, active].T @ full / np.maximum(sizes, 1.0e-9)
    radii = np.linalg.norm(full[:, None, :] - centers[None, :, :], axis=2)
    radius = np.maximum(0.045, (radii * np.minimum(1.0, 3.0 * weights[:, active])).max(axis=0))
    frames = scene.frame_end
    strips = rig.animation_data.nla_tracks[0].strips
    starts = [int(s.frame_start) - 1 for s in strips] + [frames]
    walk = strips[-1].action
    begin = starts[-2] + walk.pose_markers["Stride begin"].frame - 1
    end = starts[-2] + walk.pose_markers["Stride end"].frame - 1
    travel = np.array(walk["Travel in metres"], dtype="<f4")
    contact = np.array(walk["Contacts"], dtype="<f4")
    if len(starts) != 11 or len(travel) != frames - starts[-2] + 1 or round(contact[-1]) != end - begin:
        raise ValueError("Timeline markers")
    packed, lids = matrices(scene, rig, names, centers, frames)
    samples = packed.astype(np.float64) / UNITS
    markers = np.unique(
        [*starts, begin - 1, begin, begin + 1, end - 1, end, end + 1, 108, 155, 184, 249, 383, 428]
    )
    tolerance = np.array(
        [
            0.000175
            if "paw" in k or "toes" in k
            else 0.00053
            if k.startswith(("ear", "pencil", "tail", "head"))
            else 0.00069
            for k in names
        ]
    )
    keep, error = sparse(samples, radius, markers, tolerance)
    print(
        "Animation",
        len(active),
        "joints,",
        frames,
        "frames,",
        int(keep.sum()),
        "keys. Peak fit error",
        round(float(error.max()) * 1000, 3),
        "mm",
        flush=True,
    )
    result = io.BytesIO()
    result.write(
        struct.pack(
            "<4s7H",
            b"LXF1",
            scene.render.fps,
            len(names),
            len(meshes),
            len(starts),
            begin,
            end,
            len(contact),
        )
    )
    result.write(np.array(starts, dtype="<u2").tobytes())
    result.write(contact.tobytes())
    result.write(travel.tobytes())
    result.write(lids)
    for i, name in enumerate(names):
        size = 10 if np.any(packed[:, i, 7:]) else 7
        idx = np.flatnonzero(keep[:, i])
        key = name.encode()
        result.write(struct.pack("<BBH3f", len(key), size, len(idx), *centers[i]))
        result.write(key)
        result.write(blocks(np.column_stack([idx, packed[idx, i, :size]])))
    print("Timeline bytes", result.tell(), flush=True)
    for mesh in meshes:
        result.write(vertex_bytes(mesh, remapping))
    output.parent.mkdir(exist_ok=True, parents=True)
    output.write_bytes(result.getvalue())
    print(output, output.stat().st_size, flush=True)


if __name__ == "__main__":
    if not bpy.app.background:
        raise RuntimeError("Export in background mode")
    target = Path(sys.argv[sys.argv.index("--") + 1]).resolve()
    if target.suffix != ".bin":
        raise ValueError("Choose a .bin output file")
    save(target)
