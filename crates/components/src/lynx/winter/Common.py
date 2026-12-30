import bpy, math, numpy as np, os, sys
from pathlib import Path
from mathutils import Vector
from math import sin, cos, pi, sqrt

C, D = bpy.context, bpy.data
scene = C.scene
rig = D.objects["Lynx Rig"]
rng = np.random.default_rng(2444)


def smooth(v, a, b):
    t = np.clip((v - a) / (b - a), 0, 1)
    return t * t * (3.0 - 2.0 * t)


def bell(v, c, r):
    return np.exp(-(((v - c) / r) ** 2))


def unit(v):
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-8)


def coords(mesh, normal="co"):
    p = np.empty((len(mesh.vertices), 3), np.float32)
    mesh.vertices.foreach_get(normal, p.ravel())
    return p


def setco(mesh, p):
    mesh.vertices.foreach_set("co", np.ascontiguousarray(p, dtype=np.float32).ravel())
    mesh.update()


def attr(mesh, name, fmt, val, domain="POINT"):
    a = mesh.attributes.get(name) or mesh.attributes.new(name, fmt, domain)
    key = {"BYTE_COLOR": "color_srgb", "FLOAT_VECTOR": "vector"}.get(fmt, "value")
    a.data.foreach_set(
        key, np.ascontiguousarray(val, dtype=bool if fmt == "BOOLEAN" else np.float32).ravel()
    )


def color(mesh, rgb):
    attr(mesh, "Coat", "BYTE_COLOR", np.column_stack([np.clip(rgb, 0, 1), np.ones(len(rgb))]))
    mesh.color_attributes.active_color = mesh.color_attributes["Coat"]
    mesh.polygons.foreach_set("use_smooth", np.ones(len(mesh.polygons), bool))
    mesh.update()


def mesh(name, v, f):
    o = D.objects[name]
    mat = o.data.materials[0]
    o.vertex_groups.clear()
    m = D.meshes.new(name + " • V4")
    m.from_pydata(v, [], f)
    m.materials.append(mat)
    m.update()
    o.data = m
    return o


def bind(o, groups, rep=1):
    o.vertex_groups.clear()
    for name, values in groups.items():
        if not values:
            continue
        g = o.vertex_groups.new(name=name)
        for weight, ids in values.items():
            if rep != 1:
                ids = (np.array(ids)[:, None] * rep + np.arange(rep)).ravel().tolist()
            if ids:
                g.add(ids, float(weight), "REPLACE")


def mix(a, b, t):
    return a + np.asarray(t)[..., None] * (np.asarray(b) - a)


def panel(rows, cols, wrap=False, flip=False):
    p = np.arange(rows * cols).reshape(rows, cols)
    a = p[:-1, :] if wrap else p[:-1, :-1]
    b = np.roll(p, -1, axis=1)[:-1, : a.shape[1]]
    f = np.stack([a, b, b + cols, a + cols], -1).reshape(-1, 4)
    return f[:, ::-1] if flip else f


def pack(x, y, z):
    return np.stack(np.broadcast_arrays(x, y, z), axis=-1)


def basis(t, n):
    axis = unit(np.cross(t, n))
    lateral = unit(np.cross(t, axis))
    return axis, lateral


def mittens(p):
    x, y, z = p.T
    local = abs(x) - 84.0
    forward = np.where(y < 0.0, -300.0 - y, 314.0 - y)

    def bean(cx, cy, width, span, angle=0.0):
        dx = local - cx
        dy = forward - cy
        return np.sqrt(
            ((cos(angle) * dx + sin(angle) * dy) / width) ** 2
            + ((cos(angle) * dy - sin(angle) * dx) / span) ** 2
        )

    radius = bean(0.35, 8.6, 25.8, 19.35)
    tip = bean(-1.0, 24.1, 17.87, 13.39)
    outer = bean(17.0, -7.0, 13.6, 15.13, 0.22)
    inner = bean(-16.0, -6.75, 13.41, 14.39, -0.29)
    heel = bean(0.4, -12.2, 10.19, 12.21)

    def union(a, b, k=0.276):
        return np.minimum(a, b) - k * 0.25 * np.maximum(1.0 - abs(a - b) / k, 0.0) ** 2

    palm = union(union(radius, tip, 0.23), union(union(inner, outer), heel, 0.12), 0.237) + 0.21 * bell(
        local, 0.4, 3.71
    ) * bell(forward, 36.0, 6.11)
    digits = np.minimum.reduce(
        [
            bean(x, y, w, h, a)
            for x, y, w, h, a in [
                (-34.0, 51.0, 9.69, 15.7, -0.315),
                (-11.3, 66.0, 10.5, 15.9, -0.122),
                (11.4, 65.7, 10.7, 15.9, 0.086),
                (34.6, 50.4, 9.63, 15.1, 0.342),
            ]
        ]
    )
    cushion = np.minimum(palm, digits)
    base = smooth(z, 15.4, 5.7)
    ball = smooth(cushion, 1.167, 0.761)
    weight = ball * base
    return local, forward, palm, digits, cushion, weight
